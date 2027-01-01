/**
 * When things happened in the chats of one year: times, models and costs, never
 * a word of what was said. `session::messages` with `content: "usage"` leaves
 * the text out before it reaches this worker.
 */

import { familyOf, publicName } from './models.ts'
import { LONGEST_WORKING_RUN_HOURS } from './report/agents.ts'
import { HOUR_MS } from './report/days.ts'
import type { Family, History, HistoryModel, Prompt } from './report/types.ts'

/** What `session::list` tells of a chat, as far as this worker reads it. */
export interface Session {
  session_id: string
  kind?: string
  created_at: number
  updated_at: number
  title?: string
  forked_from?: string | null
  metadata?: Record<string, unknown> | null
}

/** One entry of `session::messages`, without its content. */
export interface Entry {
  entry_id: string
  message?: {
    role: string
    timestamp: number
    model?: string
    provider?: string
    usage?: { cost_usd?: number | null } | null
  } | null
}

export interface Chat {
  session: Session
  entries: readonly Entry[]
}

/**
 * Whether a person typed the message. A message sent with a key has an entry
 * named after it: `msg-` from the ADE and the terminal app, `cc_` from a chat's
 * Claude Code terminal, where `cc_peer_` is another session's message. Other
 * workers have keys of their own forms, or none.
 * `harness/contracts/typed-messages.json` is the contract, which the senders'
 * tests and this worker's hold to.
 */
const isTyped = (entryId: string) => /^e_idem_(?:msg-|cc_(?!peer_))/.test(entryId)

/** The chat whose agent started this one. A fork of a sub-agent keeps the name, but a person started it. */
const parentOf = ({ metadata, forked_from }: Session): string | null => {
  if (forked_from) return null
  const parent = metadata?.parent_session_id
  return typeof parent === 'string' && parent !== '' ? parent : null
}

/** An id the session manager made up: for each message a fork copies or an import brings, and for one sent without a key. */
const isMadeUp = (entryId: string) => /^e_[0-9a-f]{32}$/.test(entryId)

/**
 * Where a chat's own messages begin, behind those copied into a fork or brought
 * by an import. A clock that ran ahead can make a copied one look new, so the
 * time only decides where nothing better is known.
 */
function ownFrom({ forked_from, metadata, created_at }: Session, entries: readonly Entry[], parent?: readonly Entry[]) {
  if (!forked_from && !metadata?.imported_at) return 0
  // An answer has the time of the machine it was stored on, so up to the last one from before the chat all are copied.
  let own =
    1 +
    entries.findLastIndex(
      ({ entry_id, message }) => isMadeUp(entry_id) && message?.role === 'assistant' && message.timestamp < created_at,
    )
  // A fork begins with what its parent begins with.
  let same = 0
  while (same < entries.length && isMadeUp(entries[same]!.entry_id) && isSame(entries[same]!, parent?.[same])) same += 1
  own = Math.max(own, same)
  for (; own < entries.length; own += 1) {
    const { entry_id, message } = entries[own]!
    if (!isMadeUp(entry_id)) break
    if (!message || message.timestamp < created_at) continue
    // An import brings no usage, so an answer with one is new.
    if (forked_from ? parent || message.role !== 'assistant' : message.usage) break
  }
  // What that answer in an import was to.
  const before = entries[own - 1]
  const isAsked = before?.message && before.message.role !== 'assistant' && before.message.timestamp >= created_at
  return !forked_from && isAsked && own < entries.length ? own - 1 : own
}

const isSame = (a: Entry, b: Entry | undefined) =>
  b !== undefined && a.message?.role === b.message?.role && a.message?.timestamp === b.message?.timestamp

/** Whether an entry tells of a time before the chat was taken over from another tool. */
const isImported = ({ metadata, created_at }: Session, entryId: string, at: number): boolean =>
  Boolean(metadata?.imported_at) && at < created_at && !entryId.startsWith('e_idem_')

/** Chats of people, touched in the year: no test runs and no automations. */
export const isOfYear = (session: Session, from: number, until: number) =>
  (session.kind ?? 'user') === 'user' && session.updated_at >= from && session.created_at < until

export function buildHistory(chats: readonly Chat[], from: number, until: number): History {
  const threads: string[] = []
  const models: HistoryModel[] = []
  const modelIndexes = new Map<string, number>()
  const model = (id: string | undefined, provider: string | undefined) => {
    const name = id ? publicName(id) : null
    if (name === null) return undefined
    const known = modelIndexes.get(name)
    if (known !== undefined) return known
    modelIndexes.set(name, models.length)
    return models.push({ name, family: familyOf(id ?? '', provider) }) - 1
  }
  const history: History = {
    threads,
    models,
    prompts: [],
    settled: [],
    turns: [],
    tasks: [],
    spend: [],
  }
  /** The models a chat used, by when: who handed a task on. */
  const used = new Map<string, { at: number; model: number | undefined }[]>()
  const started: { session: Session; to: number | undefined }[] = []
  const entriesOf = new Map(chats.map(({ session, entries }) => [session.session_id, entries]))

  for (const { session, entries } of chats) {
    const t = threads.push(session.session_id) - 1
    const isSubagent = parentOf(session) !== null
    const isSideChat = typeof session.metadata?.side_chat_of === 'string'
    const archivedAt = session.metadata?.archived_at
    if (typeof archivedAt === 'number' && archivedAt >= from && archivedAt < until && !isSubagent)
      history.settled.push(t)

    const answers: { at: number; family: Family; model: number | undefined }[] = []
    let turn: { startedAt: number; endedAt: number } | null = null
    const closeTurn = () => {
      if (turn) {
        const startedAt = Math.max(turn.startedAt, from)
        const endedAt = Math.min(turn.endedAt, until)
        const isCut = startedAt !== turn.startedAt || endedAt !== turn.endedAt
        // Cut at New Year, one that was open for too long to be all work would look like a short one.
        const isTooLong = isCut && turn.endedAt - turn.startedAt > LONGEST_WORKING_RUN_HOURS * HOUR_MS
        if (endedAt > startedAt) history.turns.push(isTooLong ? [t, startedAt, endedAt, true] : [t, startedAt, endedAt])
      }
      turn = null
    }
    /** Waiting for an answer that says which model they went to. */
    let waiting: Prompt[] = []
    const own = ownFrom(session, entries, entriesOf.get(session.forked_from ?? ''))
    for (const { entry_id, message } of entries.slice(own)) {
      if (!message) continue
      const at = message.timestamp
      if (isImported(session, entry_id, at)) continue
      // What happened around the year only says when its work began and ended, and with which model.
      const isInYear = at >= from && at < until
      // An agent that wakes itself, or a worker that wakes it, leaves a custom message.
      if (message.role === 'user' || message.role === 'custom') {
        closeTurn()
        // A message that waited in the queue keeps the time it was written, and
        // its turn only starts when the one before it is done.
        const last = answers.at(-1)
        const startedAt = Math.max(at, last?.at ?? 0)
        turn = { startedAt, endedAt: startedAt }
        if (isInYear && message.role === 'user' && !isSubagent && isTyped(entry_id)) {
          // Until its answer says which model it went to, that is the chat's last one.
          const prompt: Prompt = { t, at, family: last?.family ?? 'other', m: last?.model }
          history.prompts.push(prompt)
          waiting.push(prompt)
        }
        continue
      }
      if (message.role !== 'assistant') continue
      const m = model(message.model, message.provider)
      const family = familyOf(message.model ?? '', message.provider)
      if (turn) turn.endedAt = Math.max(turn.endedAt, at)
      for (const prompt of waiting) {
        prompt.family = family
        prompt.m = m
      }
      waiting = []
      answers.push({ at, family, model: m })
      if (!isInYear) continue
      const usd = message.usage?.cost_usd
      if (typeof usd === 'number' && Number.isFinite(usd) && usd > 0)
        history.spend.push({ at, family, usd, ...(m === undefined ? {} : { m }) })
    }
    closeTurn()
    used.set(session.session_id, answers)
    const isHandedOver = session.created_at >= from && session.created_at < until
    if (isSubagent && !isSideChat && isHandedOver && answers.length > 0)
      started.push({ session, to: answers[0]?.model })
  }

  for (const { session, to } of started) {
    const before = (used.get(parentOf(session) ?? '') ?? []).filter(({ at }) => at <= session.created_at)
    const giver = before.at(-1)?.model
    history.tasks.push({
      ...(giver === undefined ? {} : { from: giver }),
      ...(to === undefined ? {} : { to }),
    })
  }
  history.prompts.sort((a, b) => a.at - b.at)
  return history
}
