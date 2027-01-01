import { useSyncExternalStore } from 'react'
import type { SaveResult } from '@/lib/backend/approval-gate-config'

/**
 * What a person has to know about saves of the approval gate's settings. Kept
 * outside the page: a save may end after the page closed, and what it says
 * stays until somebody has read it.
 */
let notices: readonly string[] = []
const listeners = new Set<() => void>()

function show(next: readonly string[]) {
  notices = next
  for (const listener of listeners) listener()
}

export function addSaveNotice(notice: string): void {
  if (!notices.includes(notice)) show([...notices, notice])
}

/** What there is to say about a save of `what`. */
export function noteSave(
  {
    notSaved,
    known,
    notice,
  }: Pick<SaveResult, 'notSaved' | 'known' | 'notice'>,
  what: string,
): void {
  const how = known ? 'Not saved' : 'Not known to be saved'
  if (notSaved) addSaveNotice(`${how}: ${what}. ${notSaved}`)
  if (notice) addSaveNotice(notice)
}

export function clearSaveNotices(): void {
  show([])
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useSaveNotices(): readonly string[] {
  return useSyncExternalStore(subscribe, () => notices)
}
