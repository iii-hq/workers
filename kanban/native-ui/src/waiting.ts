/**
 * What waits for the person: the open questions, read once and then kept by
 * the events that bring and close them, and the answers on their way.
 */

import { batch, createSignal } from '@iii-dev/native-ui'
import { type AskAnswer, type ChangeEvent, kanban, type OpenAsk, type Outcome, openAsk, type Summary } from './api'
import { type Asks, applyAsk, endOf, endWords, forMe, isOwn, refusal, UNHEARD } from './asks'
import { last } from './format'
import {
  agentOf,
  boardRows,
  complete,
  loaded,
  nameOf,
  needWhole,
  OFFLINE,
  onChange,
  online,
  onSwitch,
  readable,
  signed,
  toast,
  unsure,
} from './state'

const [asks, setAsks] = createSignal<Asks>(new Map())
/** Answers on their way: the question's id → what was answered, in words. */
const [sending, setSending] = createSignal<ReadonlyMap<string, string>>(new Map())
/** What became of the last answer to a question that is still open, in a sentence. */
const [refused, setRefused] = createSignal<ReadonlyMap<string, string>>(new Map())

/** Answers given here that arrived: the question's id → what was answered, in words. */
const [said, setSaid] = createSignal<ReadonlyMap<string, string>>(new Map())

export { asks, refused, said, sending }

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

onSwitch(() => {
  asked += 1
  came = new Map()
  setAsks(new Map())
  void readAsks()
})

/** A burst of events that bring more than they say is one read. */
function soon(): void {
  if (timer !== undefined) clearTimeout(timer)
  timer = setTimeout(() => {
    timer = undefined
    void readAsks()
  }, 300)
}

function hear(event: ChangeEvent, late: boolean): void {
  const { ticket, comment } = event
  if (!ticket) return
  if (comment?.answer && comment.parent_id) closed.add(comment.parent_id)
  const fresh = comment && !closed.has(comment.id) ? openAsk(comment, ticket.id) : null
  if (fresh) came.set(fresh.id, fresh)
  const next = applyAsk(asks(), event, closed, late)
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
  const lost = [...asks().values()].filter((a) => forMe(a) && !held.has(a.ticket_id))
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

/** The person's open questions of each ticket, the oldest first: they are answered in the order they were asked. */
export function byTicket(all: Asks): Map<string, OpenAsk[]> {
  const out = new Map<string, OpenAsk[]>()
  for (const ask of all.values()) if (forMe(ask)) out.set(ask.ticket_id, [...(out.get(ask.ticket_id) ?? []), ask])
  for (const list of out.values()) list.sort((a, b) => a.asked_at - b.asked_at)
  return out
}

/** How many of a ticket's open questions wait for somebody else of the team. */
export function forOthers(all: Asks): Map<string, number> {
  const out = new Map<string, number>()
  for (const ask of all.values()) if (!forMe(ask)) out.set(ask.ticket_id, (out.get(ask.ticket_id) ?? 0) + 1)
  return out
}

/** Ticket id → when what waits there was asked last; a ticket whose question the app couldn't read is there too, at 0. */
export function waitsOf(
  rows: readonly Summary[],
  asksOf: ReadonlyMap<string, readonly OpenAsk[]>,
  others: ReadonlyMap<string, number> = new Map(),
): Map<string, number> {
  const out = new Map<string, number>()
  for (const t of rows) {
    const newest = last(asksOf.get(t.id) ?? [])
    if (newest) out.set(t.id, newest.asked_at)
    else if (t.open_questions > (others.get(t.id) ?? 0)) out.set(t.id, 0)
  }
  return out
}

/** Who asks: an agent by its name; a session without a profile, by whose ticket it is, or by whose agent. */
export function askerOf(ask: Pick<OpenAsk, 'author' | 'owner'>, assignee: string | null | undefined): string {
  if (agentOf(ask.author)) return signed(ask.author, ask.owner)
  if (!forMe(ask)) return `An agent of ${nameOf(ask.owner as string)}`
  const holder = agentOf(assignee)
  return holder && !holder.person ? holder.name : 'An agent'
}

/** Where an answer given outside the board says it came from. */
const PERSON: readonly string[] = ['user', 'chat', 'message', 'kanban']
/** Who wrote something on a ticket, to the person reading it; `owner`: whose agent, or who, on a team's board. */
export const writerOf = (id: string, owner?: string | null): string =>
  !PERSON.includes(id) ? signed(id, owner) : owner && owner !== 'user' ? nameOf(owner) : 'You'
export const isPerson = (id: string): boolean => PERSON.includes(id) || !!agentOf(id)?.person

/** What to do about an answer that only the ticket has. */
export const WRITE_TO_IT = 'Your answer is on the ticket. Write to the agent in the conversation.'

/** An answer given here (`answers` null: let the agent decide), and the words for it. */
export interface Given {
  answers: AskAnswer[] | null
  said: string
}
/** What was answered here to each question and may have arrived: the answers to one that was tried again can differ. */
const given = new Map<string, Given[]>()

/** The answer given on this device that is the one a question got, on whichever try it arrived. */
export const givenAs = (ask: OpenAsk, got: { text: string; outcome: Outcome }): Given | undefined =>
  last((given.get(ask.id) ?? []).filter((g) => isOwn(got, ask.items, g.answers)))

/** How an answer from here ended a question; `given` is the one that arrived: this one, or one tried before it. */
export interface Ended {
  outcome: Outcome
  given: Given
}

/**
 * Sends an answer (`answers` null: let the agent decide) and resolves with how that ended the question, or null when
 * it didn't. One at a time for each question: a second touch does nothing. A refusal says why and leaves the question
 * as it was. `onScreen`: the question itself is being looked at, and says how it went; nothing else has to.
 */
export async function answer(
  ask: OpenAsk,
  key: string,
  answers: AskAnswer[] | null,
  words: string,
  onScreen: () => boolean = () => false,
): Promise<Ended | null> {
  const tell: typeof toast = (text, kind) => {
    if (!onScreen()) toast(text, kind)
  }
  const refuse = (why: string, told = why) => {
    setRefused(put(refused(), ask.id, why))
    tell(told, 'error')
  }
  if (sending().has(ask.id)) return null
  // A widget on Home answers without the board, and then nothing here says that a question ended.
  const followed = asks().has(ask.id)
  if (!online()) {
    toast(OFFLINE, 'error')
    return null
  }
  const mine: Given = { answers, said: words }
  given.set(ask.id, [...(given.get(ask.id) ?? []), mine])
  batch(() => {
    setSending(put(sending(), ask.id, words))
    setRefused(put(refused(), ask.id, null))
  })
  const done = (outcome: Outcome, given = mine): Ended => {
    batch(() => {
      close(ask.id)
      setSaid(put(said(), ask.id, given.said))
    })
    if (outcome === 'not_delivered') tell(`${key}: ${UNHEARD}. ${WRITE_TO_IT}`)
    else tell(`${key}: ${given.said}`, 'success')
    return { outcome, given }
  }
  try {
    const outcome = await kanban.answer(ask, answers)
    if (outcome !== 'withdrawn' && outcome !== 'expired_default') return done(outcome)
    // It ended before this came, and the worker keeps how: these words are not what was said.
    close(ask.id)
    tell(`${key}: ${endOf(outcome, 'You', null)}`)
    return null
  } catch (err) {
    const why = refusal(readable(err))
    const over = why !== readable(err)
    const unknown = unsure(err)
    // Nobody said whether it arrived, or the question is over: the ticket has how it ended.
    const read = unknown || over ? await kanban.ticket(ask.ticket_id).catch(() => null) : null
    const reply = read?.comments.find((c) => c.parent_id === ask.id && c.answer)
    const arrived = reply?.answer && givenAs(ask, reply.answer)
    // Refused, it is not one that can still arrive.
    if (!unknown)
      given.set(
        ask.id,
        (given.get(ask.id) ?? []).filter((g) => g !== mine || g === arrived),
      )
    if (reply?.answer) {
      // What was answered here: it had arrived, on this try or on one before it.
      if (arrived) return done(reply.answer.outcome, arrived)
      batch(() => close(ask.id))
      if (over) tell(`${key}: ${why}`, 'error')
      else tell(`${key}: ${endWords(reply.answer, writerOf(reply.author, reply.owner))}`)
      return null
    }
    // It ended while this answer was on its way, by an event that said so.
    if (followed && !asks().has(ask.id)) {
      if (!unknown) tell(`${key}: ${why}`, 'error')
      return null
    }
    // Still open, the choice is given back: a second answer to a question the first one closed is refused, so it does
    // no harm.
    if (unknown) {
      const next = read
        ? 'The question is still open: you can answer again.'
        : 'The ticket says so once the engine answers.'
      const doubt = `It isn't known whether your answer arrived. ${next}`
      refuse(doubt, `${key}: ${doubt}`)
    } else {
      refuse(`Your answer didn't go: ${why}`, `Couldn't answer ${key}: ${why}`)
      // Already over, says the worker, and no event said so here.
      if (over) void readAsks()
    }
    return null
  } finally {
    setSending(put(sending(), ask.id, null))
  }
}
