/**
 * The questions agents ask on tickets: which are open, which can be answered
 * right on a card, what an answer is made of, and the words for one that is
 * over. Pure: no `iii`.
 */

import type { AskAnswer, AskItem, ChangeEvent, Comment, OpenAsk, Outcome } from './api'
import { openAsk } from './api'

export type Asks = ReadonlyMap<string, OpenAsk>

/** Whether it waits for the person. An agent of somebody else on the team hears an answer only from their machine. */
export const forMe = (ask: { owner?: string | null }): boolean => !ask.owner || ask.owner === 'user'

/** The most characters of each answer that fit side by side on a card, by how many there are. */
const SHORT = [0, 36, 18, 10]

/** The answers a card shows as buttons: one question, one choice, at most three short ones. Null = the ticket asks it. */
export function quickAnswers(ask: OpenAsk): AskItem['options'] | null {
  const [item, ...rest] = ask.items
  if (!item || rest.length || item.multi) return null
  const most = SHORT[item.options.length]
  if (!most) return null
  // The same words twice can't be told apart, in the answer neither.
  if (new Set(item.options.map((o) => o.label)).size !== item.options.length) return null
  return item.options.every((o) => [...o.label].length <= most) ? item.options : null
}

/** Between two answers side by side, in dp. */
export const BETWEEN = 6
/** What a small button takes, in dp: its letters and the room around them. */
const taken = (label: string) => 26 + 6.8 * [...label].length

/**
 * How the answers of a card share its `width`: alike, or each by its words where one of them needs more. Null = not even
 * so: a button never cuts what it answers, and the ticket asks it.
 */
export function sharesOf(answers: readonly { label: string }[], width: number): number[] | null {
  const each = answers.map((o) => taken(o.label))
  const free = width - BETWEEN * (each.length - 1)
  if (Math.max(...each) <= free / each.length) return each.map(() => 1)
  return each.reduce((sum, w) => sum + w, 0) <= free ? each.map(Math.round) : null
}

/** The question itself, and what the agent wrote after it: it ends at the first `?` with more behind it, or the line. */
export function lead(question: string): { ask: string; more: string } {
  const text = question.trim()
  const marks = [text.indexOf('? ') + 1, text.indexOf('?\n') + 1, text.indexOf('\n')].filter((at) => at > 0)
  if (!marks.length) return { ask: text, more: '' }
  const at = Math.min(...marks)
  return { ask: text.slice(0, at).trim(), more: text.slice(at).trim() }
}

/** What a card says of an ask. */
export function headline(ask: OpenAsk): string {
  const first = lead(ask.items[0]?.question ?? '').ask
  return ask.items.length > 1 ? `${first} And ${ask.items.length - 1} more` : first
}

/** The person's picks for one question of an ask: options by their words, and words of their own. */
export interface Pick {
  options: readonly string[]
  other: string
}

export const EMPTY_PICK: Pick = { options: [], other: '' }

export const isAnswered = (pick: Pick | undefined) => !!pick && (pick.options.length > 0 || !!pick.other.trim())

/** The answers to send, one per question in order; a question left alone goes as skipped. */
export function answersOf(items: readonly AskItem[], picks: readonly (Pick | undefined)[]): AskAnswer[] {
  return items.map((item, i) => {
    const pick = picks[i]
    const { header } = item
    if (!pick || !isAnswered(pick)) return { header, skipped: true }
    const other = pick.other.trim()
    // One choice or words of one's own, never both; where several can be chosen, the words go with them.
    if (!item.multi) return other ? { header, other } : { header, choice: pick.options[0] }
    return { header, ...(pick.options.length ? { choices: [...pick.options] } : {}), ...(other ? { other } : {}) }
  })
}

/** An answer to one question as it is written down: `Overlap: 30 days`. */
const written = (header: string, parts: readonly string[]) => `${header}: ${parts.join(', ') || '(skipped)'}`

/**
 * Whether the answer a question got is the one given here (`answers` null: let the agent decide). The words written
 * down are all there is to go by: the harness puts several choices in the question's order, the kanban worker (for an
 * agent that is gone) in the person's.
 */
export function isOwn(
  got: { text: string; outcome: Outcome },
  items: readonly AskItem[],
  answers: readonly AskAnswer[] | null,
): boolean {
  if (['withdrawn', 'expired_default', 'unknown'].includes(got.outcome)) return false
  if (!answers) return got.outcome === 'dismissed' || got.text === 'Let the agent decide.'
  const parts = (a: AskAnswer) => [a.choice ?? '', ...(a.choices ?? []), a.other?.trim() ?? ''].filter(Boolean)
  const asGiven = answers.map((a) => written(a.header, parts(a)))
  const inOrder = answers.map((a, i) => {
    const labels = (items[i]?.options ?? []).map((o) => o.label)
    const own = parts(a)
    return written(a.header, [...labels.filter((l) => own.includes(l)), ...own.filter((p) => !labels.includes(p))])
  })
  return [asGiven, inOrder].some((lines) => lines.join('\n') === got.text.trim())
}

/** Why an answer was refused, as the harness says it, in words for a person. */
export function refusal(message: string): string {
  if (/withdrawn by the asker/.test(message)) return 'The question was taken back'
  const by = /already answered(?: by ([a-z-]+))?/.exec(message)
  if (!by) return message
  if (by[1] === 'expiry') return 'It stopped waiting and went on by itself'
  return by[1] === 'chat' ? 'It was already answered in the Chat' : 'It was already answered somewhere else'
}

/**
 * The open questions after an event: its comment asks or closes one, and a
 * ticket that says it has none has none. `null` when the ticket has more than
 * the app knows of: they have to be read. A `late` event (state.ts
 * `onChange`) still asks or closes, but how many the ticket had then is old.
 */
export function applyAsk(asks: Asks, event: ChangeEvent, closed: ReadonlySet<string>, late = false): Asks | null {
  const t = event.ticket
  if (!t) return asks
  let next: Map<string, OpenAsk> | undefined
  const change = () => {
    next ??= new Map(asks)
    return next
  }
  const { comment } = event
  if (comment?.answer && comment.parent_id && asks.has(comment.parent_id)) change().delete(comment.parent_id)
  const asked = comment && !closed.has(comment.id) ? openAsk(comment, t.id) : null
  if (asked && !asks.has(asked.id)) change().set(asked.id, asked)
  if (late) return next ?? asks
  const mine = [...(next ?? asks).values()].filter((a) => a.ticket_id === t.id)
  if (t.deleted_at || !t.open_questions) for (const a of mine) change().delete(a.id)
  else if (mine.length < t.open_questions) return null
  return next ?? asks
}

/** An answer the harness couldn't hand over: it is on the ticket, and only there. */
export const UNHEARD = "The agent had stopped waiting and didn't get it"

/** How a question ended, for the one who was reading it. `said` null: the agent was let decide. */
export function endOf(outcome: Outcome, who: string, said: string | null): string {
  if (outcome === 'withdrawn') return 'The question was taken back'
  if (outcome === 'expired_default') return 'Nobody answered in time, so it went on by itself'
  if (outcome === 'unknown') return said ? `The question is closed: ${said}` : 'The question is closed'
  const told =
    outcome === 'dismissed' || said === null
      ? `${who} let it decide`
      : said
        ? `${who} answered: ${said}`
        : `${who} answered`
  return outcome === 'not_delivered' ? `${told}. ${UNHEARD}` : told
}

export const endWords = (answer: { text: string; outcome: Outcome }, who: string): string =>
  endOf(answer.outcome, who, plainAnswer(answer.text))

/** `Overlap: 30 days` → `30 days`; several questions keep their headers. */
export function plainAnswer(text: string): string {
  const lines = text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
  if (lines.length !== 1) return lines.join('; ')
  const at = lines[0].indexOf(': ')
  return at > 0 && at <= 40 ? lines[0].slice(at + 2) : lines[0]
}

/**
 * The same answer where the conversation shows it: the words as they were written, with their lines, each question's
 * a paragraph of its own.
 */
export function wholeAnswer(text: string, items: readonly AskItem[]): string {
  const all = text.trim()
  if (items.length < 2) {
    const start = items.length ? `${items[0].header}: ` : ''
    if (start && all.startsWith(start)) return all.slice(start.length).trim()
    return all.includes('\n') ? all : plainAnswer(all)
  }
  const out: string[] = []
  let next = 0
  for (const line of all.split('\n')) {
    // The worker writes one answer after the other, in the order of the questions.
    if (next < items.length && line.startsWith(`${items[next].header}: `)) {
      next += 1
      if (out.length) out.push('')
    }
    out.push(line)
  }
  return out.join('\n')
}

/** The question a reply closed, or null. */
export const closedBy = (comments: readonly Comment[], reply: Comment): Comment | null =>
  (reply.answer && comments.find((c) => c.id === reply.parent_id && c.question)) || null
