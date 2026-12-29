/**
 * The chats at a usage limit, and those the harness tries again because their
 * provider was away, for the whole tab: listed once when the engine
 * has them and again after a lost connection, kept current by
 * `harness::usage-limits::on-changed`. What a press did shows only through that
 * record, so two devices never say different things.
 */
import { useEffect, useState, useSyncExternalStore } from 'react'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import type { LimitsSaid } from '@/lib/limit-gap'
import { nextWordsChange } from '@/lib/limit-wait-words'
import {
  LIMITS_CHANGED_FUNCTION_ID,
  type LimitWait,
  listLimitWaits,
  parseLimitWait,
} from '@/lib/limit-waits'

const WATCH_FN = 'ade::limits-watch'
let waits: ReadonlyMap<string, LimitWait> = new Map()
/** See {@link useLimitWaits}. */
let carryingOn: ReadonlyMap<string, CarriesOn> = new Map()
const NOTHING_SAID: LimitsSaid = { chats: new Set(), listed: false }
/** See {@link useLimitsSaid}. */
let said = NOTHING_SAID
let active = false
let off: (() => void)[] = []
/** The chats an event told of since the list that is on its way was asked for. */
let told = new Set<string>()
let lists = 0
let again: ReturnType<typeof setTimeout> | undefined
const listeners = new Set<() => void>()

/** When a chat carries on by itself. In the past, something holds it still, or
 *  it is trying: that is no failure either, until the harness says so. */
export interface CarriesOn {
  untilMs: number
  /** What it waits for: its limit, or an answer of its provider. */
  reason: Exclude<LimitWait['reason'], 'signed_out'>
}

/** `before` itself, when nothing in it changed. */
function thoseThatCarryOn(
  all: ReadonlyMap<string, LimitWait>,
  before: ReadonlyMap<string, CarriesOn>,
): ReadonlyMap<string, CarriesOn> {
  const next = new Map<string, CarriesOn>()
  let same = true
  for (const { sessionId, reason, state, dueAtMs } of all.values()) {
    // A new sign-in is the person's to do.
    if (reason === 'signed_out') continue
    if (state !== 'waiting' || dueAtMs === null) continue
    const was = before.get(sessionId)
    const kept =
      was?.untilMs === dueAtMs && was.reason === reason ? was : undefined
    if (!kept) same = false
    next.set(sessionId, kept ?? { untilMs: dueAtMs, reason })
  }
  return same && next.size === before.size ? before : next
}

/** `before` itself, when nothing in it changed. While a turn tries the limit
 *  again, the record is from before that try. */
function saidBy(
  all: ReadonlyMap<string, LimitWait>,
  listed: boolean,
  before: LimitsSaid,
): LimitsSaid {
  const chats = new Set<string>()
  for (const { sessionId, trying } of all.values())
    if (!trying) chats.add(sessionId)
  const same =
    listed === before.listed &&
    chats.size === before.chats.size &&
    [...chats].every((id) => before.chats.has(id))
  return same ? before : { chats, listed }
}

function set(next: ReadonlyMap<string, LimitWait>, listed = said.listed): void {
  waits = next
  carryingOn = thoseThatCarryOn(next, carryingOn)
  said = saidBy(next, listed, said)
  for (const listener of listeners) listener()
}

/** How long the last answer holds while the harness is away, or back and can't
 *  be read: it restarts within seconds, and a chat that waits is not "Limited"
 *  meanwhile. */
const AWAY_MS = 120_000
let away: ReturnType<typeof setTimeout> | undefined

const AGAIN_MS = 5_000
const AGAIN_AT_MOST_MS = 60_000

async function list(client: IiiClient, pause = AGAIN_MS): Promise<void> {
  clearTimeout(again)
  lists += 1
  const read = lists
  told = new Set()
  try {
    const listed = await listLimitWaits(client)
    // A later list, or none wanted any more.
    if (read !== lists || !active) return
    const next = new Map(listed.map((wait) => [wait.sessionId, wait]))
    // An event is newer than a list that was read before it came.
    for (const id of told) {
      const wait = waits.get(id)
      if (wait) next.set(id, wait)
      else next.delete(id)
    }
    clearTimeout(away)
    set(next, true)
  } catch {
    // Keep the last answer, and ask again: nothing else would before the next
    // connection.
    if (read !== lists || !active) return
    const next = Math.min(pause * 2, AGAIN_AT_MOST_MS)
    again = setTimeout(() => void list(client, next), pause)
  }
}

/** Ask the harness how the chats stand, where an event can't be relied on. */
export async function readLimitWaitsAgain(): Promise<void> {
  if (active) await list(await getIiiClient())
}

function changed(payload: unknown): void {
  const event = payload as {
    session_id?: unknown
    wait?: unknown
    provider_wait?: unknown
  } | null
  if (typeof event?.session_id !== 'string') return
  told.add(event.session_id)
  const next = new Map(waits)
  const wait = parseLimitWait(event.wait ?? event.provider_wait)
  if (wait) next.set(event.session_id, wait)
  else next.delete(event.session_id)
  set(next)
}

function start(): void {
  if (active) return
  active = true
  void (async () => {
    try {
      const client = await getIiiClient()
      if (!active) return
      const localFnId = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      off.push(client.on(localFnId, changed))
      off.push(
        client.observe(
          LIMITS_CHANGED_FUNCTION_ID,
          `${localFnId}::${client.browserId}`,
        ),
      )
      // Says the state at once, so this is the first list too.
      off.push(
        client.addConnectionStateListener((state) => {
          if (state !== 'connected') return
          // What changed while it was away is in no list that was read before.
          set(waits, false)
          void list(client)
        }),
      )
    } catch {
      active = false
    }
  })()
}

function stop(): void {
  if (!active) return
  active = false
  clearTimeout(again)
  for (const dispose of off) dispose()
  off = []
  set(waits, false)
  clearTimeout(away)
  away = setTimeout(() => set(new Map()), AWAY_MS)
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function useStore(enabled: boolean): void {
  const caps = useChatCapabilities(enabled)
  useEffect(() => {
    if (!enabled) return
    if (caps.limits) start()
    else if (caps.loaded) stop()
  }, [enabled, caps.limits, caps.loaded])
}

const getCarryingOn = () => carryingOn

/**
 * Every chat that waits for its limit or its provider and will carry on by
 * itself, for a list of chats: nothing failed there and nobody is needed. The map and its entries
 * stay the same objects while nothing about them changes.
 */
export function useLimitWaits(enabled = true): ReadonlyMap<string, CarriesOn> {
  useStore(enabled)
  return useSyncExternalStore(subscribe, getCarryingOn, getCarryingOn)
}

/** Keep the store current without drawing anything, for {@link carriesOnByItself}. */
export const useLimitWatch = useStore

/** Whether the harness has said by now that the chat carries on by itself. */
export const carriesOnByItself = (sessionId: string): boolean =>
  carryingOn.has(sessionId)

const getSaid = () => said

/** What the harness has said of these chats, beside {@link useLimitWaits}. */
export function useLimitsSaid(): LimitsSaid {
  return useSyncExternalStore(subscribe, getSaid, getSaid)
}

/** The chat's record, null when it stands at no limit and waits for no provider. A change of another chat's draws nothing here. */
export function useLimitWait(
  sessionId: string | null | undefined,
  enabled = true,
): LimitWait | null {
  useStore(enabled)
  const get = () => (sessionId ? (waits.get(sessionId) ?? null) : null)
  return useSyncExternalStore(subscribe, get, get)
}

/** The time to word `wait` with: it moves only when the words may change. */
export function useWordsNow(wait: LimitWait | null): number {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    if (!wait) return
    let timer: ReturnType<typeof setTimeout> | undefined
    const tick = () => {
      clearTimeout(timer)
      const at = Date.now()
      setNow(at)
      timer = setTimeout(tick, nextWordsChange(wait, at) - at)
    }
    tick()
    // A timer stands still while the computer sleeps.
    window.addEventListener('focus', tick)
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearTimeout(timer)
      window.removeEventListener('focus', tick)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [wait])
  return now
}

/** Tests and stories. */
export function seedLimitWaitsForTests(seed: readonly LimitWait[]): void {
  set(new Map(seed.map((wait) => [wait.sessionId, wait])), true)
}

/** Tests: stop observing and forget everything. */
export function resetLimitWaitsForTests(): void {
  stop()
  clearTimeout(away)
  set(new Map(), false)
}
