import { useSyncExternalStore } from 'react'
import { checkEntry, partEntries, storePartChoice } from '@/lib/part-entries'
import { getConfiguration } from '@/pages/Configuration/tabs/WorkersTab/api'
import { usePickerEntry } from './use-picker-entry'

export type EffortDisplay = 'word' | 'bars'
const id = partEntries.effortDisplay
const edits = 'iii:effort-display-edited'
const listeners = new Set<() => void>()

/** What the engine said last, so the button starts as it will stay. */
const COPY = 'iii-effort-display'
function copied(): EffortDisplay {
  try {
    return localStorage.getItem(COPY) === 'bars' ? 'bars' : 'word'
  } catch {
    return 'word'
  }
}
function keep(display: EffortDisplay) {
  try {
    if (display === 'bars') localStorage.setItem(COPY, display)
    else localStorage.removeItem(COPY)
  } catch {
    // The next page starts with the word, until the engine answers.
  }
}
let state = { display: copied(), failed: false }
let pending: EffortDisplay | null = null

function publish(display: EffortDisplay, failed = false) {
  if (state.display === display && state.failed === failed) return
  state = { display, failed }
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

const read = () => state
export function useEffortDisplay() {
  return useSyncExternalStore(subscribe, read, read)
}

export function chooseEffortDisplay(display: EffortDisplay) {
  pending = display
  publish(display)
  window.dispatchEvent(new Event(edits))
}

// usePickerEntry serializes saves and retries a pending choice on reconnect.
async function refresh(closed: () => boolean) {
  const choice = pending
  if (choice) {
    try {
      await storePartChoice(id, choice)
    } catch (error) {
      if (pending === choice) publish(choice, true)
      throw error
    }
    if (pending === choice) {
      pending = null
      keep(choice)
      publish(choice)
    }
    return
  }
  await checkEntry(id)
  const value = await getConfiguration(id)
  if (closed() || pending) return
  const display = value === 'bars' ? 'bars' : 'word'
  keep(display)
  publish(display)
}

export function EffortDisplaySync() {
  usePickerEntry(id, refresh, edits)
  return null
}
