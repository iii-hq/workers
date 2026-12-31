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
let active = false
let off: (() => void)[] = []
/** The chats an event told of since the list that is on its way was asked for. */
let told = new Set<string>()
let lists = 0
let again: ReturnType<typeof setTimeout> | undefined
/** Who waits for the next list that could be read. */
let readers: (() => void)[] = []
const listeners = new Set<() => void>()

/** When a chat carries on by itself. In the past, something holds it still. */
export interface CarriesOn {
  untilMs: number
}

/** `before` itself, when nothing in it changed. */
function thoseThatCarryOn(
  all: ReadonlyMap<string, LimitWait>,
  before: ReadonlyMap<string, CarriesOn>,
): ReadonlyMap<string, CarriesOn> {
  const next = new Map<string, CarriesOn>()
  let same = true
  for (const wait of all.values()) {
    const { sessionId, reason, state, trying, dueAtMs } = wait
    if (reason !== 'limit') continue
    if (state !== 'waiting' || trying || dueAtMs === null) continue
    const was = before.get(sessionId)
    const kept = was?.untilMs === dueAtMs ? was : undefined
    if (!kept) same = false
    next.set(sessionId, kept ?? { untilMs: dueAtMs })
  }
  return same && next.size === before.size ? before : next
}

const isSame = (a: LimitWait, b: LimitWait) =>
  (Object.keys(b) as (keyof LimitWait)[]).every((key) => a[key] === b[key])

/** A record that says the same stays the same object: a press on it goes on. */
function set(all: ReadonlyMap<string, LimitWait>): void {
  const next = new Map(all)
  for (const [id, wait] of all) {
    const was = waits.get(id)
    if (was && isSame(was, wait)) next.set(id, was)
  }
  waits = next
  carryingOn = thoseThatCarryOn(next, carryingOn)
  for (const listener of listeners) listener()
}

function letReadersGo(): void {
  const waiting = readers
  readers = []
  for (const go of waiting) go()
}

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
    set(next)
    letReadersGo()
  } catch {
    // Keep the last answer, and ask again: nothing else would before the next
    // connection.
    if (read !== lists || !active) return
    const next = Math.min(pause * 2, AGAIN_AT_MOST_MS)
    again = setTimeout(() => void list(client, next), pause)
  }
}

/**
 * Ask the harness how the chats stand, where an event can't be relied on.
 * Done only when it has said so: a list that fails is asked for again.
 */
export async function readLimitWaitsAgain(): Promise<void> {
  if (!active) return
  const client = await getIiiClient()
  if (!active) return
  await new Promise<void>((read) => {
    readers.push(read)
    void list(client)
  })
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
          if (state === 'connected') void list(client)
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
  set(new Map())
  letReadersGo()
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
 * Every chat that waits for its limit and will carry on by itself, for a list
 * of chats: nothing failed there and nobody is needed. The map and its entries
 * stay the same objects while nothing about them changes.
 */
export function useLimitWaits(enabled = true): ReadonlyMap<string, CarriesOn> {
  useStore(enabled)
  return useSyncExternalStore(subscribe, getCarryingOn, getCarryingOn)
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
    let next = 0
    const tick = () => {
      clearTimeout(timer)
      const at = Date.now()
      setNow(at)
      next = nextWordsChange(wait, at)
      timer = setTimeout(tick, next - at)
    }
    tick()
    // A timer stands still while the computer sleeps. The list that is read
    // after it brings the same record, and nothing else may tell.
    const unsubscribe = subscribe(() => {
      if (Date.now() >= next) tick()
    })
    window.addEventListener('focus', tick)
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearTimeout(timer)
      unsubscribe()
      window.removeEventListener('focus', tick)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [wait])
  return now
}

/** Tests and stories. */
export function seedLimitWaitsForTests(seed: readonly LimitWait[]): void {
  set(new Map(seed.map((wait) => [wait.sessionId, wait])))
}

/** Tests: stop observing and forget everything. */
export function resetLimitWaitsForTests(): void {
  stop()
  set(new Map())
}
