/**
 * When things happened in the chats of one year: times, models and costs, never
 * a word of what was said. `session::messages` with `content: "usage"` leaves
 * the text out before it reaches this worker.
 */

import { familyOf, publicName } from './models.ts'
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

/**
 * Whether an entry was in another chat or tool first. A fork copies the messages
 * before it, and an import brings those of another tool. Both keep their times
 * and get new ids, so an entry named after a key is never one.
 */
const isCopy = ({ forked_from, metadata, created_at }: Session, entryId: string, at: number): boolean =>
  Boolean(forked_from || metadata?.imported_at) && at < created_at && !entryId.startsWith('e_idem_')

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
      if (turn && turn.endedAt > turn.startedAt) history.turns.push([t, turn.startedAt, turn.endedAt])
      turn = null
    }
    /** Waiting for an answer that says which model they went to. */
    let waiting: Prompt[] = []
    for (const { entry_id, message } of entries) {
      if (!message) continue
      const at = message.timestamp
      if (at < from || at >= until || isCopy(session, entry_id, at)) continue
      // An agent that wakes itself, or a worker that wakes it, leaves a custom message.
      if (message.role === 'user' || message.role === 'custom') {
        closeTurn()
        // A message that waited in the queue keeps the time it was written, and
        // its turn only starts when the one before it is done.
        const last = answers.at(-1)
        const startedAt = Math.max(at, last?.at ?? 0)
        turn = { startedAt, endedAt: startedAt }
        if (message.role === 'user' && !isSubagent && isTyped(entry_id)) {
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
      const usd = message.usage?.cost_usd
      if (typeof usd === 'number' && Number.isFinite(usd) && usd > 0)
        history.spend.push({ at, family, usd, ...(m === undefined ? {} : { m }) })
    }
    closeTurn()
    used.set(session.session_id, answers)
    if (isSubagent && !isSideChat && answers.length > 0) started.push({ session, to: answers[0]?.model })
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
