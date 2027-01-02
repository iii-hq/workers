/**
 * How the linked items of the chats in the list stand, kept current: every chat
 * with links is asked for once, and again when the harness says that something
 * changed there or the connection was gone. The event never says how an item
 * stands, so it only marks its chat.
 */
import type { IiiClient } from '@/lib/iii-client'
import {
  LINKS_CHANGED_FUNCTION_ID,
  type LinkReading,
  readLinkStandings,
  STANDING_LIMIT,
} from '@/lib/linked-items'

export type LinkReadings = ReadonlyMap<string, readonly LinkReading[]>

const HANDLER = 'iii::console::link_readings'
/** Several readers answer about the same time: one read for all of them. */
export const READINGS_SETTLE_MS = 300
/** A read that failed is tried again after this, then twice as late each time. */
export const READINGS_AGAIN_MS = 5_000
const AGAIN_AT_MOST_MS = 60_000

export interface LinkReadingsWatch {
  /** The chats to know it of; one that is new is asked for. */
  want: (sessionIds: readonly string[]) => void
  /** Ask for all of them again. */
  refresh: () => void
  stop: () => void
}

type Client = Pick<
  IiiClient,
  'addConnectionStateListener' | 'browserId' | 'call' | 'observe' | 'on'
>

/** Whether they say the same, whenever that was read: a list that draws again
 *  with every reading would do so for nothing. */
const same = (
  a: readonly LinkReading[] | undefined,
  b: readonly LinkReading[] | undefined,
) => {
  const said = (readings: typeof a) =>
    JSON.stringify(readings?.map((one) => ({ ...one, readAtMs: undefined })))
  return said(a) === said(b)
}

let sequence = 0

/** `onChange` gets a new map when a chat stands otherwise; the readings of all
 *  others in it are the same objects as before. */
export function watchLinkReadings(
  client: Client,
  onChange: (readings: LinkReadings) => void,
  before: LinkReadings = new Map(),
): LinkReadingsWatch {
  let readings = before
  let wanted: ReadonlySet<string> = new Set()
  const due = new Set<string>()
  let connected = false
  let asking = false
  let stopped = false
  let pause = READINGS_AGAIN_MS
  let settle: ReturnType<typeof setTimeout> | undefined
  let again: ReturnType<typeof setTimeout> | undefined

  function take(
    ids: readonly string[],
    standings: ReadonlyMap<string, readonly LinkReading[]>,
  ) {
    const next = new Map(readings)
    let changed = false
    for (const id of ids) {
      const [was, is] = [next.get(id), standings.get(id)]
      if (same(was, is)) continue
      changed = true
      if (is) next.set(id, is)
      else next.delete(id)
    }
    if (!changed) return
    readings = next
    onChange(readings)
  }

  async function ask() {
    if (asking || stopped || !connected) return
    const ids = [...due].slice(0, STANDING_LIMIT)
    if (ids.length === 0) return
    clearTimeout(again)
    asking = true
    // An event that comes while they are read marks its chat anew.
    for (const id of ids) due.delete(id)
    try {
      const standings = await readLinkStandings(client, ids)
      if (stopped) return
      pause = READINGS_AGAIN_MS
      take(ids, standings)
    } catch {
      // What was read before stays. Nothing else would ask for these again.
      for (const id of ids) if (wanted.has(id)) due.add(id)
      if (!stopped) again = setTimeout(ask, pause)
      pause = Math.min(pause * 2, AGAIN_AT_MOST_MS)
      return
    } finally {
      asking = false
    }
    void ask()
  }

  function refresh() {
    for (const id of wanted) due.add(id)
    void ask()
  }

  const handler = `${HANDLER}::${++sequence}`
  const off = [
    client.on(handler, (payload: unknown) => {
      const id = (payload as { session_id?: unknown } | null)?.session_id
      if (typeof id !== 'string' || !wanted.has(id)) return
      due.add(id)
      settle ??= setTimeout(() => {
        settle = undefined
        void ask()
      }, READINGS_SETTLE_MS)
    }),
    client.observe(
      LINKS_CHANGED_FUNCTION_ID,
      `${handler}::${client.browserId}`,
    ),
    // Says the state at once. What changed while it was gone, nobody told.
    client.addConnectionStateListener((state) => {
      const was = connected
      connected = state === 'connected'
      if (connected && !was) refresh()
    }),
  ]

  return {
    want(sessionIds) {
      const next = new Set(sessionIds)
      for (const id of next) if (!wanted.has(id)) due.add(id)
      for (const id of due) if (!next.has(id)) due.delete(id)
      wanted = next
      void ask()
    },
    refresh,
    stop() {
      stopped = true
      clearTimeout(settle)
      clearTimeout(again)
      for (const dispose of off) dispose()
    },
  }
}
