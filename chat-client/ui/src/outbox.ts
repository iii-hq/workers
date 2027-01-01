/**
 * What the person sent and this machine's worker does not have yet: the page lost its connection, or the worker is
 * restarting. It is on the browser's disk only for that long, so that a reload does not lose it.
 */

import { errorCode } from '@iii-dev/console-ui/format'
import type { FileInfo, Message, PersonRef, Question, Spoken, Thing } from './api'
import type { Asking } from './ask'

export interface Outbound {
  id: string
  /** The team and the person it was written as: it never goes out as somebody else. */
  as: string
  conversation: string
  thread: string | null
  /** With a thread: it stands in the conversation, too. */
  also?: boolean
  text: string
  files: FileInfo[]
  /** A question to answer by pressing. */
  ask?: Asking
  things?: readonly Thing[]
  voice?: Spoken
  at: number
  /** Why the worker refused it. */
  error?: string
}

const KEY = 'chat-client:out:'

const isOutbound = (value: unknown): value is Outbound => {
  const out = value as Partial<Outbound> | null
  return (
    typeof out?.id === 'string' &&
    typeof out.as === 'string' &&
    typeof out.conversation === 'string' &&
    typeof out.text === 'string' &&
    typeof out.at === 'number' &&
    Array.isArray(out.files)
  )
}

/** One entry for each message, so that two tabs never write over each other. */
export function load(): Outbound[] {
  const found: Outbound[] = []
  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(KEY)) continue
      const value: unknown = JSON.parse(localStorage.getItem(key) ?? 'null')
      if (isOutbound(value)) found.push(value)
      else localStorage.removeItem(key)
    }
  } catch {
    // A browser that keeps nothing: what waits lives as long as the tab.
  }
  return found.sort((a, b) => a.at - b.at)
}

export function keep(out: Outbound): void {
  try {
    localStorage.setItem(KEY + out.id, JSON.stringify(out))
  } catch {
    // As above.
  }
}

export function drop(id: string): void {
  try {
    localStorage.removeItem(KEY + id)
  } catch {
    // As above.
  }
}

/** A question that nobody answered yet. Whom it asks, the worker says once it has it. */
const unanswered = ({ question, options, several, count }: Asking): Question => ({
  question,
  several,
  count,
  options: options.map((text) => ({ text, mine: false, my_number: null, people: [], total: 0 })),
  waiting: [],
  asked: 0,
  answered: 0,
})

/** The sound of a voice message, which the worker has already. */
const soundOf = ({ file }: Spoken): FileInfo => ({
  id: file,
  name: 'Voice message.wav',
  mime: 'audio/wav',
  size: 0,
  width: null,
  height: null,
})

/** As it looks in its conversation until the worker has it. */
export function asMessage(out: Outbound, me: PersonRef): Message {
  const sound = out.voice && soundOf(out.voice)
  return {
    id: out.id,
    conversation: out.conversation,
    seq: 0,
    person: me,
    mine: true,
    at: out.at,
    text: out.text,
    said: out.text,
    ask: out.ask ? unanswered(out.ask) : null,
    things: [...(out.things ?? [])],
    voice: out.voice && sound ? { ...out.voice, file: sound } : null,
    thread: out.thread,
    files: sound ? [...out.files, sound] : out.files,
    mentions_me: false,
    agent: false,
    edited: false,
    deleted: false,
    happened: null,
    reactions: [],
    replies: null,
    sending: out.error ? 'failed' : 'waiting',
    error: out.error ?? null,
    outbox_id: out.id,
    doubt: null,
    also: out.also === true,
    me: false,
    previews: [],
    forward: null,
    app: null,
    pinned: null,
    saved: false,
    reminder: null,
  }
}

const LATER = new Set(['TIMEOUT', 'NOT_READY', 'OFFLINE', 'STORAGE'])

/** The worker did not answer, or can not now: the same message may go later. Its other answers are a no. */
export function later(error: unknown): boolean {
  const code = errorCode(error)
  return !code || !/^[A-Z][A-Z_]+$/.test(code) || LATER.has(code)
}
