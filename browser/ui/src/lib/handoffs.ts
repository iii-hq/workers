/**
 * What waits for a person (`browser::handoff`), over all tabs: shared by the
 * page's bar, its tab strip and the floating previews. Two sources fill it.
 * The worker's events are at once but reach only whoever listens; a read of
 * `browser::sessions::list` has what was asked before, but may answer late.
 * So a read never undoes an event that arrived after the read began, nor
 * what a read that began later already said.
 */

import type { ExtensionIii, Host } from '@iii-dev/console-ui'
import { useEffect, useSyncExternalStore } from 'react'
import { z } from 'zod'
import {
  BROWSER_ON_HANDOFF_REQUESTED_FUNCTION_ID,
  BROWSER_ON_HANDOFF_RESOLVED_FUNCTION_ID,
  BROWSER_ON_SESSION_STOPPED_FUNCTION_ID,
  type BrowserHandoff,
  type BrowserSessionInfo,
  handoffSchema,
  listBrowserSessions,
} from './browser'
import { useBrowserEvent } from './events'

export interface WaitingHandoff extends BrowserHandoff {
  session_id: string
}

const requestedSchema = handoffSchema.extend({ session_id: z.string() })
const resolvedSchema = z.object({ handoff_id: z.string(), timestamp: z.number() })
const stoppedSchema = z.object({ session_id: z.string() })

/** A worker that restarted counts its ids from the start again; the time
 * tells its requests from the earlier ones. */
export const handoffKey = (h: BrowserHandoff): string => `${h.handoff_id}@${h.timestamp}`

/** By then the observers of a page that just mounted or reconnected listen. */
const SETTLED_MS = 2_000

let waiting: readonly WaitingHandoff[] = []
/** The event count each request arrived at (0: from a read). */
const arrived = new Map<string, number>()
/** When the last request of each id ended. */
const ended = new Map<string, number>()
let events = 0
let reads = 0
/** The latest-begun read whose answer is in. */
let lastRead = 0
const listeners = new Set<() => void>()

function set(next: readonly WaitingHandoff[]) {
  if (next.length === waiting.length && next.every((h, i) => handoffKey(h) === handoffKey(waiting[i])))
    return
  waiting = next
  for (const key of arrived.keys()) if (!next.some((h) => handoffKey(h) === key)) arrived.delete(key)
  for (const listener of [...listeners]) listener()
}

const inOrder = (list: WaitingHandoff[]) => list.sort((a, b) => a.timestamp - b.timestamp)

export function subscribeHandoffs(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Every request nobody answered yet, oldest first. */
export function waitingHandoffs(): readonly WaitingHandoff[] {
  return waiting
}

export function handoffRequested(payload: unknown): void {
  const parsed = requestedSchema.safeParse(payload)
  if (!parsed.success) return
  const handoff = parsed.data
  // Its end overtook it.
  if (handoff.timestamp <= (ended.get(handoff.handoff_id) ?? -1)) return
  const key = handoffKey(handoff)
  arrived.set(key, ++events)
  set(inOrder([...waiting.filter((h) => handoffKey(h) !== key), handoff]))
}

/** A request ended: answered, timed out, or its tab closed. */
export function handoffResolved(payload: unknown): void {
  const parsed = resolvedSchema.safeParse(payload)
  if (!parsed.success) return
  ended.set(parsed.data.handoff_id, parsed.data.timestamp)
  set(waiting.filter((h) => h.handoff_id !== parsed.data.handoff_id))
}

function tabStopped(payload: unknown): void {
  const parsed = stoppedSchema.safeParse(payload)
  if (parsed.success) set(waiting.filter((h) => h.session_id !== parsed.data.session_id))
}

/** A read of the tab list begins; hand its answer to what this returns, which
 * says whether it was used: not after the answer of a read that began later. */
export function handoffRead(): (sessions: readonly BrowserSessionInfo[]) => boolean {
  const begun = events
  const mine = ++reads
  return (sessions) => {
    if (mine < lastRead) return false
    lastRead = mine
    const read = sessions
      .flatMap((s) => (s.handoffs ?? []).map((h) => ({ ...h, session_id: s.session_id })))
      .filter((h) => h.timestamp > (ended.get(h.handoff_id) ?? -1))
    const keys = new Set(read.map(handoffKey))
    const since = waiting.filter(
      (h) => !keys.has(handoffKey(h)) && (arrived.get(handoffKey(h)) ?? 0) > begun,
    )
    set(inOrder([...read, ...since]))
    return true
  }
}

/** The tab list, its waiting requests noted on the way. */
export async function readBrowserSessions(iii: ExtensionIii): Promise<BrowserSessionInfo[]> {
  const done = handoffRead()
  const sessions = await listBrowserSessions(iii)
  // Overtaken, yet the worker may have looked later for this one than for the
  // other: neither answer is sure to be the newest, so ask again.
  if (!done(sessions)) readBrowserSessions(iii).catch(() => {})
  return sessions
}

/** Every request that waits for a person, live. */
export function useWaitingHandoffs(host: Host, refresh?: () => void): readonly WaitingHandoff[] {
  const all = useSyncExternalStore(subscribeHandoffs, waitingHandoffs, waitingHandoffs)
  const listen = { host, enabled: true }
  useBrowserEvent({
    ...listen,
    functionId: BROWSER_ON_HANDOFF_REQUESTED_FUNCTION_ID,
    fnId: 'iii::browser-ui::handoff',
    onEvent: handoffRequested,
  })
  useBrowserEvent({
    ...listen,
    functionId: BROWSER_ON_HANDOFF_RESOLVED_FUNCTION_ID,
    fnId: 'iii::browser-ui::handoff-resolved',
    onEvent: handoffResolved,
  })
  useBrowserEvent({
    ...listen,
    functionId: BROWSER_ON_SESSION_STOPPED_FUNCTION_ID,
    fnId: 'iii::browser-ui::handoff-stopped',
    onEvent: tabStopped,
  })
  // What was asked before anyone listened here, or while a locked phone or a
  // lost connection kept the events away.
  useEffect(() => {
    let again: number | undefined
    const once = () => {
      if (document.hidden) return
      // On the page, update the tab strip and its holders from this same read.
      // A floating preview has no strip.
      if (refresh) refresh()
      else readBrowserSessions(host.iii).catch(() => {})
    }
    // Nothing tells when an observer is active: a second read finds what was
    // asked between the first one and that moment.
    const read = () => {
      once()
      window.clearTimeout(again)
      again = window.setTimeout(once, SETTLED_MS)
    }
    // The tab strip already reads once on mount.
    if (refresh) again = window.setTimeout(once, SETTLED_MS)
    else read()
    let connected = true
    const off = host.iii.addConnectionStateListener((state) => {
      const now = state === 'connected'
      if (now && !connected) read()
      connected = now
    })
    document.addEventListener('visibilitychange', read)
    window.addEventListener('online', read)
    return () => {
      off()
      window.clearTimeout(again)
      document.removeEventListener('visibilitychange', read)
      window.removeEventListener('online', read)
    }
  }, [host, refresh])
  return all
}

/** Test seam. */
export function resetHandoffs(): void {
  waiting = []
  arrived.clear()
  ended.clear()
}
