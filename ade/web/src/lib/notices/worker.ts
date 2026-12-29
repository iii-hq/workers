/**
 * The notifications worker's side of notices (`notifications::*`): what an
 * agent, a rule or a worker sends the person. It decides who gives it, as the
 * harness does for its own; this file only calls and parses.
 */

import { isFunctionNotFound } from '@/lib/errors'
import type { IiiClient } from '@/lib/iii-client'
import type { Notice, NoticeEvent, NoticesHarness, Presence } from './harness'

const PRESENT = 'notifications::present'
const SHOWN = 'notifications::shown'
const CLOSE = 'notifications::close'
const ON_CHANGED = 'notifications::on-changed'
const WATCH_FN = 'ade::notifications-watch'
const CALL_MS = 4_000
/** Longer ago is no longer: the worker counts to 2^32. */
const LONG_AGO_MS = 24 * 3_600_000
/** The harness has ids of its own. */
const PREFIX = 'told:'

type Raw = Record<string, unknown>
const record = (value: unknown): Raw =>
  value && typeof value === 'object' ? (value as Raw) : {}
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value ? value : undefined

/** Only an address that opens a page and nothing else. */
function plainLink(value: unknown): string | undefined {
  const link = text(value)
  if (!link) return undefined
  try {
    const { protocol, username, password } = new URL(link)
    return protocol === 'https:' && !username && !password ? link : undefined
  } catch {
    return undefined
  }
}

export function parseNotification(value: unknown): Notice | null {
  const raw = record(value)
  const id = text(raw.id)
  const title = text(raw.title)
  const { revision, news } = raw
  if (!id || !title || typeof revision !== 'number') return null
  const said = text(raw.text)
  const link = plainLink(raw.link)
  return {
    id: `${PREFIX}${id}`,
    session_id: text(raw.session_id) ?? '',
    kind: 'told',
    revision,
    news: typeof news === 'number' ? Math.min(news, revision) : revision,
    told: {
      title,
      ...(said ? { text: said } : {}),
      ...(link ? { link } : {}),
      urgent: raw.urgency === 'urgent',
      byAgent: raw.by_agent === true,
    },
  }
}

export function parseNotificationEvent(value: unknown): NoticeEvent | null {
  const { op, notification, ring, all, id, revision } = record(value)
  if (op === 'take-back') {
    if (typeof id !== 'string' || typeof revision !== 'number') return null
    const gone: Notice = {
      id: `${PREFIX}${id}`,
      session_id: '',
      kind: 'told',
      revision,
      news: revision,
    }
    return { op, notice: gone }
  }
  const notice = parseNotification(notification)
  if (op !== 'show' || !notice) return null
  return {
    op,
    notice,
    ...(typeof ring === 'string' ? { ring } : {}),
    ...(all === true ? { show_on: 'all' } : {}),
  }
}

const own = ({ id }: Notice) => id.startsWith(PREFIX)
const bare = ({ id }: Notice) => id.slice(PREFIX.length)

export function notificationsWorker(client: IiiClient): NoticesHarness {
  const ask = (id: string, payload: Raw) =>
    client.call(id, payload, { timeoutMs: CALL_MS })
  return {
    present: async ({ device_id, used_at_ms_ago, chats, shows, gone }) => {
      const { sound, system } = shows
      const answer = await ask(PRESENT, {
        device_id,
        chats,
        shows: { sound, system },
        ...(used_at_ms_ago === undefined
          ? {}
          : { used_at_ms_ago: Math.min(used_at_ms_ago, LONG_AGO_MS) }),
        ...(gone ? { gone } : {}),
      })
      const { notifications } = record(answer)
      return (Array.isArray(notifications) ? notifications : [])
        .map(parseNotification)
        .filter((notice) => notice !== null)
    },
    shown: async (device_id, notice) => {
      const { revision } = notice
      await ask(SHOWN, { device_id, id: bare(notice), revision })
    },
    closed: async (notice) => {
      await ask(CLOSE, { id: bare(notice) })
    },
    onChanged: (listener) => {
      const fn = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      const off = client.on(fn, (payload: unknown) => {
        const event = parseNotificationEvent(payload)
        if (event) listener(event)
      })
      const stop = client.observe(ON_CHANGED, `${fn}::${client.browserId}`)
      return () => {
        stop()
        off()
      }
    },
    onReady: () => () => {},
    onConnection: (listener) => client.addConnectionStateListener(listener),
    leavesTheBell: true,
  }
}

/** After the worker did not answer, the next try. */
const AGAIN_MS = 5_000
const AGAIN_AT_MOST_MS = 60_000

/**
 * The harness and the worker as one, for one desk: one list, one sound at a
 * time, and whoever sent a notice hears what became of it. Each does without
 * the other: while the worker does not answer, what it had open stays up.
 */
export function withWorker(
  harness: NoticesHarness | null,
  worker: NoticesHarness,
  /** The engine has it now. */
  isThere: () => boolean,
): NoticesHarness {
  const readies = new Set<() => void>()
  const of = (notice: Notice) => (own(notice) || !harness ? worker : harness)
  let open: Notice[] = []
  let failures = 0
  let retry: ReturnType<typeof setTimeout> | undefined
  let hear: ((event: NoticeEvent) => void) | undefined
  let offWorker: (() => void) | undefined

  /** From the first moment it is there: before it is asked what is open. */
  const listen = () => {
    if (offWorker || !hear || !isThere()) return
    offWorker = worker.onChanged((event) => {
      // What it has open is known in between too.
      const { op, notice, ring, show_on } = event
      const had = open.some(({ id }) => id === notice.id)
      open = open.filter(({ id }) => id !== notice.id)
      if (op === 'show' && (had || ring || show_on)) open.push(notice)
      hear?.(event)
    })
  }

  const askWorker = async (presence: Presence): Promise<Notice[]> => {
    if (!isThere()) return open
    listen()
    try {
      open = await worker.present(presence)
      failures = 0
    } catch (err) {
      if (!harness) throw err
      // Asked anew by itself: the harness has answered, and waits for nobody.
      if (!presence.gone && !isFunctionNotFound(err)) {
        const pause = Math.min(AGAIN_MS * 2 ** failures, AGAIN_AT_MOST_MS)
        failures += 1
        clearTimeout(retry)
        retry = setTimeout(() => {
          for (const ready of readies) ready()
        }, pause)
      }
    }
    return open
  }

  return {
    present: async (presence) => {
      const [chats, told] = await Promise.all([
        harness?.present(presence) ?? [],
        askWorker(presence),
      ])
      return [...chats, ...told]
    },
    shown: (deviceId, notice) => of(notice).shown(deviceId, notice),
    closed: async (notice) => {
      open = open.filter(({ id }) => id !== notice.id)
      await of(notice).closed?.(notice)
    },
    onChanged: (listener) => {
      const offHarness = harness?.onChanged(listener)
      hear = listener
      listen()
      return () => {
        hear = undefined
        offWorker?.()
        offWorker = undefined
        offHarness?.()
      }
    },
    onReady: (listener) => {
      readies.add(listener)
      const off = harness?.onReady(listener)
      return () => {
        readies.delete(listener)
        if (readies.size === 0) clearTimeout(retry)
        off?.()
      }
    },
    onConnection: (listener) => (harness ?? worker).onConnection(listener),
    ...(harness ? {} : { leavesTheBell: true }),
  }
}
