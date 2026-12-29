/**
 * The harness's side of notices (`harness::notices::*`): it decides once, for
 * every device, what is worth a notice and who gives it. This file only calls
 * and parses.
 */

import type { IIIConnectionState, IiiClient } from '@/lib/iii-client'

const PRESENT = 'harness::notices::present'
const SHOWN = 'harness::notices::shown'
const ON_CHANGED = 'harness::notices::on-changed'
const ON_READY = 'harness::on-ready'
const WATCH_FN = 'ade::notices-watch'
/** The harness waits ten seconds: time for a second try. */
const CALL_MS = 4_000

const KINDS = ['needs-you', 'done', 'failed', 'limit'] as const
/** `told`: somebody sent it with `notifications::send`, in words of its own. */
export type NoticeKind = (typeof KINDS)[number] | 'told'

/** The words of a notice of kind `told`: plain text, never drawn as anything else. */
export interface Told {
  title: string
  text?: string
  /** An https address. */
  link?: string
  /** It stays until it is closed or taken back. */
  urgent: boolean
  /** iii made the call for the agent of the chat. Else the chat is only what the sender says. */
  byAgent: boolean
}

export interface Notice {
  id: string
  /** The main chat, also when it was one of its sub-agents. Empty: about none. */
  session_id: string
  kind: NoticeKind
  /** What it needs the person for. Absent: the harness doesn't say. */
  asks?: 'approval' | 'input'
  /** Only ever compared: it rises, by any amount. */
  revision: number
  /** The revision that was news. Those after it only say it in other words. */
  news: number
  /** The chats of one notice for several that are done. */
  chats?: string[]
  /** The person wants no sound for it: a toast, and no notice of the system. */
  quiet?: true
  told?: Told
}

export interface NoticeEvent {
  op: 'show' | 'take-back'
  notice: Notice
  /** The one device that shows it and makes the sound. */
  ring?: string
  /** Every open console shows it. With neither: it changed where it is shown. */
  show_on?: 'all'
}

/** What this device can do for a notice. */
export interface Shows {
  sound: boolean
  system: boolean
  only_needs_you: boolean
}

export interface Presence {
  device_id: string
  /** How long ago, because clocks differ. Absent: never. */
  used_at_ms_ago?: number
  /** The chats on screen in a window in front. */
  chats: string[]
  shows: Shows
  gone?: true
}

/** The harness has not read its notices yet: ask again. */
export class HarnessStarting extends Error {
  constructor() {
    super('The harness is starting.')
  }
}

export interface NoticesHarness {
  /** Says that this device is there; answers what is open. */
  present: (presence: Presence) => Promise<Notice[]>
  shown: (deviceId: string, notice: Notice) => Promise<void>
  /** The person closed it here, so it goes everywhere. */
  closed?: (notice: Notice) => Promise<void>
  /** It says nothing of how turns end: the completion bell keeps ringing. */
  leavesTheBell?: boolean
  onChanged: (listener: (event: NoticeEvent) => void) => () => void
  /** It has started, maybe again: then it knows no device. */
  onReady: (listener: () => void) => () => void
  /** Calls back with every state, the current one first. */
  onConnection: (listener: (state: IIIConnectionState) => void) => () => void
}

type Raw = Record<string, unknown>
const record = (value: unknown): Raw =>
  value && typeof value === 'object' ? (value as Raw) : {}

/** `null` for one this console doesn't know how to show. */
export function parseNotice(value: unknown): Notice | null {
  const { id, session_id, kind, asks, revision, news, chats, quiet } =
    record(value)
  const known = KINDS.find((name) => name === kind)
  if (
    typeof id !== 'string' ||
    typeof session_id !== 'string' ||
    typeof revision !== 'number' ||
    !known
  )
    return null
  const ids = Array.isArray(chats)
    ? chats.filter((chat): chat is string => typeof chat === 'string')
    : []
  return {
    id,
    session_id,
    kind: known,
    ...(asks === 'approval' || asks === 'input' ? { asks } : {}),
    revision,
    news: typeof news === 'number' ? Math.min(news, revision) : revision,
    ...(ids.length > 1 ? { chats: ids } : {}),
    ...(quiet === true ? { quiet } : {}),
  }
}

export function parseNoticeEvent(value: unknown): NoticeEvent | null {
  const { op, notice, ring, show_on } = record(value)
  const parsed = parseNotice(notice)
  if (!parsed || (op !== 'show' && op !== 'take-back')) return null
  return {
    op,
    notice: parsed,
    ...(typeof ring === 'string' ? { ring } : {}),
    ...(show_on === 'all' ? { show_on } : {}),
  }
}

export function noticesHarness(client: IiiClient): NoticesHarness {
  const ask = async (id: string, payload: Raw): Promise<Raw> => {
    const answer = await client.call(id, payload, { timeoutMs: CALL_MS })
    if (record(answer).ok === false) throw new HarnessStarting()
    return record(answer)
  }
  const observe = (source: string, handler: (payload: unknown) => void) => {
    const fn = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
    const off = client.on(fn, handler)
    const stop = client.observe(source, `${fn}::${client.browserId}`)
    return () => {
      stop()
      off()
    }
  }
  return {
    present: async (presence) => {
      const { open } = await ask(PRESENT, { ...presence })
      return (Array.isArray(open) ? open : [])
        .map(parseNotice)
        .filter((notice) => notice !== null)
    },
    shown: async (device_id, { id, revision }) => {
      await ask(SHOWN, { device_id, id, revision })
    },
    onChanged: (listener) =>
      observe(ON_CHANGED, (payload) => {
        const event = parseNoticeEvent(payload)
        if (event) listener(event)
      }),
    onReady: (listener) => observe(ON_READY, listener),
    onConnection: (listener) => client.addConnectionStateListener(listener),
  }
}
