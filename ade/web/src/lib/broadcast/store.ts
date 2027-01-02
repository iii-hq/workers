import { useSyncExternalStore } from 'react'

/**
 * Broadcast mode: hide personal details for a stream or a shared screen
 * (`mask.ts`). Per browser, like the theme: it is about the screen in front
 * of the person. `<html data-broadcast>` says it is on, for the console's
 * own styles and for worker pages.
 */
const ON_KEY = 'iii-broadcast-mode'
const WORDS_KEY = 'iii-broadcast-words'
const CHANGE_EVENT = 'iii:broadcast-mode'

/** A shorter word would hide half of every page. A name in Chinese or
 *  Japanese has two characters. */
export const MIN_WORD_LENGTH = 3
const longEnough = (word: string) =>
  word.length >= (/^[\u0020-\u024f]*$/.test(word) ? MIN_WORD_LENGTH : 2)

// This tab keeps its choice when the browser stores nothing.
let unsaved: { on?: boolean; words?: string } = {}

function read(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function write(key: string, value: string): boolean {
  try {
    localStorage.setItem(key, value)
    return true
  } catch {
    return false
  }
}

function changed(): void {
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

export function isBroadcasting(): boolean {
  return unsaved.on ?? read(ON_KEY) === 'on'
}

export function setBroadcasting(on: boolean): void {
  unsaved = {
    ...unsaved,
    on: write(ON_KEY, on ? 'on' : 'off') ? undefined : on,
  }
  changed()
}

/** What a reload would forget: this browser stores nothing for the page. */
export function isBroadcastUnsaved(): boolean {
  return unsaved.on !== undefined || unsaved.words !== undefined
}

/** The person's own words as they typed them, one a line. */
export function loadBroadcastWords(): string {
  return unsaved.words ?? read(WORDS_KEY) ?? ''
}

export function saveBroadcastWords(text: string): void {
  unsaved = { ...unsaved, words: write(WORDS_KEY, text) ? undefined : text }
  changed()
}

/** The lines that hide something. */
export function broadcastWords(text = loadBroadcastWords()): string[] {
  return [
    ...new Set(
      text
        .split('\n')
        .map((line) => line.trim())
        .filter(longEnough),
    ),
  ]
}

export function subscribeBroadcast(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === ON_KEY || event.key === WORDS_KEY || event.key === null)
      onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useBroadcasting(): boolean {
  return useSyncExternalStore(subscribeBroadcast, isBroadcasting, () => false)
}

export function useBroadcastWords(): string {
  return useSyncExternalStore(subscribeBroadcast, loadBroadcastWords, () => '')
}

export function useBroadcastUnsaved(): boolean {
  return useSyncExternalStore(
    subscribeBroadcast,
    isBroadcastUnsaved,
    () => false,
  )
}
