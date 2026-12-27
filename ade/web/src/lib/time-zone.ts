import { useSyncExternalStore } from 'react'

/**
 * Whether messages from this browser carry its time zone, so that the agent
 * knows which day it is for the person. On unless turned off here; per
 * browser, because the zone is this browser's.
 */
const KEY = 'iii-time-zone'
const CHANGE_EVENT = 'iii:time-zone'

// This tab keeps its choice when the browser stores nothing.
let unsaved: boolean | undefined

export function isTimeZoneTold(): boolean {
  if (unsaved !== undefined) return unsaved
  try {
    return localStorage.getItem(KEY) !== 'off'
  } catch {
    return true
  }
}

export function setTimeZoneTold(on: boolean): void {
  try {
    localStorage.setItem(KEY, on ? 'on' : 'off')
    unsaved = undefined
  } catch {
    unsaved = on
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

/**
 * `options.time_zone` of a send. Turned off it says `UTC` rather than
 * nothing: a chat keeps the last zone it was told.
 */
export function timeZoneOption(): { time_zone?: string } {
  if (!isTimeZoneTold()) return { time_zone: 'UTC' }
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  return zone ? { time_zone: zone } : {}
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY || event.key === null) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useTimeZoneTold(): boolean {
  return useSyncExternalStore(subscribe, isTimeZoneTold, () => true)
}
