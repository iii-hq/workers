/**
 * What waits for the person: the open questions, read once and then kept by
 * the events that bring and close them, and the answers on their way.
 */

import { batch, createSignal } from '@iii-dev/native-ui'
import { type AskAnswer, type ChangeEvent, kanban, type OpenAsk, type Outcome, openAsk, type Summary } from './api'
import { type Asks, applyAsk, refusal } from './asks'
import { last } from './format'
import { agentOf, boardRows, complete, loaded, needWhole, OFFLINE, onChange, online, readable, toast } from './state'

const [asks, setAsks] = createSignal<Asks>(new Map())
/** Answers on their way: the question's id → what was answered, in words. */
const [sending, setSending] = createSignal<ReadonlyMap<string, string>>(new Map())
/** Why the last answer to a question didn't go. */
const [refused, setRefused] = createSignal<ReadonlyMap<string, string>>(new Map())

export { asks, refused, sending }

/** Questions known to be over: a read answered before the end can't open them again. */
const closed = new Set<string>()
/** Questions that came while a read is out: the read may have been answered before them. */
let came = new Map<string, OpenAsk>()
let asked = 0
let timer: number | undefined

const put = (map: ReadonlyMap<string, string>, id: string, value: string | null) => {
  const next = new Map(map)
  if (value === null) next.delete(id)
  else next.set(id, value)
  return next
}

function close(id: string): void {
  closed.add(id)
  if (!asks().has(id)) return
  const next = new Map(asks())
  next.delete(id)
  setAsks(next)
}

export async function readAsks(): Promise<void> {
  const ask = ++asked
  came = new Map()
  try {
    const read = await kanban.asks()
    if (ask !== asked) return
    const all = [...read, ...came.values()].filter((a) => !closed.has(a.id))
    // A question never changes: the same ones are no news.
    if (all.length !== asks().size || all.some((a) => !asks().has(a.id))) setAsks(new Map(all.map((a) => [a.id, a])))
    settle()
  } catch {
    // A worker without questions, or an engine that went: the cards still say how many wait (`open_questions`).
  }
}

/** A burst of events that bring more than they say is one read. */
function soon(): void {
  if (timer !== undefined) clearTimeout(timer)
  timer = setTimeout(() => {
    timer = undefined
    void readAsks()
  }, 300)
}

function hear(event: ChangeEvent): void {
  const { ticket, comment } = event
  if (!ticket) return
  if (comment?.answer && comment.parent_id) closed.add(comment.parent_id)
  const fresh = comment && !closed.has(comment.id) ? openAsk(comment, ticket.id) : null
  if (fresh) came.set(fresh.id, fresh)
  const next = applyAsk(asks(), event, closed)
  if (next) setAsks(next)
  else soon()
}

/**
 * A question on a ticket the app doesn't hold: past the first rows of its column (the whole board is read then), or
 * deleted (the worker still counts it; it isn't shown).
 */
export function settle(): void {
  if (!loaded()) return
  const held = new Set(boardRows().map((t) => t.id))
  const lost = [...asks().values()].filter((a) => !held.has(a.ticket_id))
  if (!lost.length) return
  if (!complete()) {
    needWhole('asks', true)
    return
  }
  const next = new Map(asks())
  for (const a of lost) next.delete(a.id)
  setAsks(next)
}

/** Keeps the questions while the app is on screen. */
export const followAsks = (): (() => void) => onChange(hear)

/** The open questions of each ticket, the oldest first: they are answered in the order they were asked. */
export function byTicket(all: Asks): Map<string, OpenAsk[]> {
  const out = new Map<string, OpenAsk[]>()
  for (const ask of all.values()) out.set(ask.ticket_id, [...(out.get(ask.ticket_id) ?? []), ask])
  for (const list of out.values()) list.sort((a, b) => a.asked_at - b.asked_at)
  return out
}

/** Ticket id → when what waits there was asked last; a ticket whose question the app couldn't read is there too, at 0. */
export function waitsOf(
  rows: readonly Summary[],
  asksOf: ReadonlyMap<string, readonly OpenAsk[]>,
): Map<string, number> {
  const out = new Map<string, number>()
  for (const t of rows) {
    const newest = last(asksOf.get(t.id) ?? [])
    if (newest) out.set(t.id, newest.asked_at)
    else if (t.open_questions > 0) out.set(t.id, 0)
  }
  return out
}

/** Who asks: an agent by its name; a session without a profile, by whose ticket it is. */
export const askerOf = (ask: Pick<OpenAsk, 'author'>, assignee: string | null | undefined): string =>
  agentOf(ask.author)?.name ?? agentOf(assignee)?.name ?? 'An agent'

const SAID: Partial<Record<Outcome, string>> = {
  not_delivered: 'kept on the ticket. The agent had stopped waiting, so nobody told it',
}

/**
 * Sends an answer (`answers` null: let the agent decide). One at a time for each question: a second touch does
 * nothing. A refusal says why and leaves the question as it was.
 */
export async function answer(ask: OpenAsk, key: string, answers: AskAnswer[] | null, said: string): Promise<boolean> {
  if (sending().has(ask.id)) return false
  if (!online()) {
    toast(OFFLINE, 'error')
    return false
  }
  batch(() => {
    setSending(put(sending(), ask.id, said))
    setRefused(put(refused(), ask.id, null))
  })
  try {
    const outcome = await kanban.answer(ask, answers)
    batch(() => close(ask.id))
    toast(`${key}: ${SAID[outcome] ?? said}`, SAID[outcome] ? 'info' : 'success')
    return true
  } catch (err) {
    const why = refusal(readable(err))
    // It was closed while this answer was on its way: the one that came first counts.
    if (!asks().has(ask.id)) toast(`${key}: ${why}`, 'error')
    else {
      setRefused(put(refused(), ask.id, why))
      toast(`Couldn't answer ${key}: ${why}`, 'error')
      // Already over, says the worker, and no event said so here.
      if (why !== readable(err)) void readAsks()
    }
    return false
  } finally {
    setSending(put(sending(), ask.id, null))
  }
}
