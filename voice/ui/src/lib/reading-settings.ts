/**
 * How this person likes to be read to. Kept in this browser, as the dictation
 * key is: the phone on a walk and the laptop at the desk each want their own.
 * The player does all of it, so it holds for every voice, and a change is heard
 * at once without making the sound again.
 */

import { useSyncExternalStore } from 'react'

export interface ReadingSettings {
  /** 1 is the voice's own pace. */
  speed: number
  /** 0 to 1. */
  volume: number
}

export const READING_SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2] as const
export const DEFAULT_READING: Readonly<ReadingSettings> = { speed: 1, volume: 1 }
export const READING_STORAGE = 'iii-voice-reading'

const within = (value: unknown, least: number, most: number, otherwise: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(most, Math.max(least, value)) : otherwise

/** Whatever was kept, by this version or another: what can't be used is the default. */
export function parseReading(kept: string | null | undefined): ReadingSettings {
  let read: Partial<Record<keyof ReadingSettings, unknown>> = {}
  try {
    const value: unknown = JSON.parse(kept ?? '{}')
    if (value && typeof value === 'object') read = value
  } catch {
    // Not ours: the defaults hold.
  }
  return {
    speed: within(read.speed, READING_SPEEDS[0], READING_SPEEDS[READING_SPEEDS.length - 1], DEFAULT_READING.speed),
    volume: within(read.volume, 0, 1, DEFAULT_READING.volume),
  }
}

const listeners = new Set<() => void>()
let current: ReadingSettings | null = null

export function readingSettings(): ReadingSettings {
  if (current) return current
  try {
    current = parseReading(window.localStorage.getItem(READING_STORAGE))
  } catch {
    // Storage can be blocked: the choice holds until the page is closed.
    current = { ...DEFAULT_READING }
  }
  return current
}

export function changeReading(change: Partial<ReadingSettings>): void {
  current = { ...readingSettings(), ...change }
  try {
    // Only what differs, so a later default reaches who never chose.
    const chosen = Object.entries(current).filter(([key, value]) => value !== DEFAULT_READING[key as keyof ReadingSettings])
    if (chosen.length) window.localStorage.setItem(READING_STORAGE, JSON.stringify(Object.fromEntries(chosen)))
    else window.localStorage.removeItem(READING_STORAGE)
  } catch {
    // As above.
  }
  for (const listener of listeners) listener()
}

export function subscribeReading(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== null && event.key !== READING_STORAGE) return
    current = null
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

export function useReadingSettings(): ReadingSettings {
  return useSyncExternalStore(subscribeReading, readingSettings, () => DEFAULT_READING)
}
