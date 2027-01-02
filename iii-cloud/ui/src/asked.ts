import { useSyncExternalStore } from 'react'
import type { WorkerError } from './types'

const KEY = (checkId: string) => `iii-cloud:asked:${checkId}`
const listeners = new Set<() => void>()
const memory = new Map<string, string>()

/** When the person handed this check to the agent: remembered per check id, best effort. */
export function askedAt(checkId: string): string | null {
  try {
    return localStorage.getItem(KEY(checkId)) ?? memory.get(checkId) ?? null
  } catch {
    return memory.get(checkId) ?? null
  }
}

export function markAsked(checkId: string, at = new Date().toISOString()) {
  memory.set(checkId, at)
  try {
    localStorage.setItem(KEY(checkId), at)
  } catch {
    // storage is best effort: the in-memory copy keeps this tab right
  }
  for (const l of [...listeners]) l()
}

/** 14:34 in the person's time zone; English (en-GB reads 24 h) whatever the browser's language. */
export const hhmm = (iso: string) =>
  new Date(iso).toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit', hour12: false })

/** `hhmm`, and the short date ("7 Dec 14:34") when the instant is not today: a time alone reads as today's. */
export const clock = (iso: string) => {
  const at = new Date(iso)
  const today = at.toDateString() === new Date().toDateString()
  return today ? hhmm(iso) : `${at.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })} ${hhmm(iso)}`
}

/** Forget every remembered hand-off (this tab's memory and the stored keys). */
export function clearAsked() {
  memory.clear()
  folderNotes.clear()
  launch = null
  said = null
  try {
    for (const k of Object.keys(localStorage)) if (k.startsWith('iii-cloud:')) localStorage.removeItem(k)
  } catch {
    // no storage: memory was all there was
  }
  for (const l of [...listeners]) l()
}

const folderNotes = new Set<string>()

/** The hand-off could not move the chat into the agent's folder: the person confirms the folder in the chat. */
export function markFolderNote(checkId: string) {
  folderNotes.add(checkId)
  for (const l of [...listeners]) l()
}

export function useFolderNote(checkId: string | undefined): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => (checkId ? folderNotes.has(checkId) : false),
  )
}

let chatsBeside = 0

/** A hand-off placed its chat beside the page: the mini chat steps aside, as it does for "Open full chat". */
export function markChatBeside() {
  chatsBeside++
  for (const l of [...listeners]) l()
}

export function useChatBeside(): number {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => chatsBeside,
  )
}

export const FOLDER_NOTE = 'Confirm the folder in the chat when asked.'

/** How the last hand-off reached a chat: delivered to the agent's own, started in a new one, or not at all. */
export type Launch =
  | { kind: 'launching' }
  /** `check`: the check it was pressed for; the sentence about it is shown for that check only. */
  | { kind: 'sent'; check?: string }
  /** The agent's chat is open, but the worker could not put anything into it: the person tells it. */
  | { kind: 'told'; check?: string }
  /** The agent has a question open: the person answers it in the chat first. */
  | { kind: 'asks'; check?: string }
  | { kind: 'waiting'; check?: string }
  | { kind: 'started' }
  | { kind: 'error'; retry: () => void }
  /** The worker refused the hand-off itself: its answer is shown, and no chat is opened. */
  /** `lost`: its answer went to a lost connection, so it may have arrived. */
  | { kind: 'refused'; error: WorkerError; lost?: true }
  /** No model to start the agent's chat on: the person picks one in a chat, then `retry` asks the worker again. */
  | { kind: 'model'; retry: () => void }
  | null
let launch: Launch = null

/** What a launch says to a screen reader (the visible note is `LaunchNote`'s). */
const LAUNCH_SAYS: Partial<Record<NonNullable<Launch>['kind'], string>> = {
  sent: "Sent to your agent's chat.",
  waiting: 'Sent to your agent. Waiting for it to pick this up.',
}

export function setLaunch(next: Launch) {
  launch = next
  const says = next ? LAUNCH_SAYS[next.kind] : undefined
  if (says) announce(says)
  for (const l of [...listeners]) l()
}

/** Drops a refusal that is still on screen (the person moved on, or dismissed it). */
export const clearRefusal = () => {
  if (launch?.kind === 'refused') setLaunch(null)
}

/** The screen a refusal that outlives its page was pressed on. */
let leftOn: string | null = null

/** The page closed on `route`. The console opens it anew after a lost connection, so what was lost with that is still said. */
export const leaveRefusal = (route: string | null) => {
  // Without one it closed before it knew its screen: the one before it counts.
  if (route !== null) leftOn = route
  if (launch?.kind === 'refused' && !launch.lost) setLaunch(null)
}

/** The page opened on `route`: a refusal from another screen goes. */
export const returnToRefusal = (route: string) => {
  if (leftOn !== null && leftOn !== route) clearRefusal()
  leftOn = null
}

export const isLaunching = () => launch?.kind === 'launching'

export function useLaunch(): Launch {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => launch,
  )
}

/** The one polite live region of the check screen (`Announcer`): the last thing it was told. */
let said: { seq: number; text: string; urgency: 'polite' } | null = null

export function announce(text: string) {
  said = { seq: (said?.seq ?? 0) + 1, text, urgency: 'polite' }
  for (const l of [...listeners]) l()
}

export function clearAnnouncement() {
  said = null
  for (const l of [...listeners]) l()
}

export function useAnnouncement() {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => said,
  )
}
