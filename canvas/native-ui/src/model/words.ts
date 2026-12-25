/** What the app calls things: a canvas, what is new on it, a round, a note. */

import type { Block, PinState, Tone } from '@iii-dev/native-ui'
import type { Agent, Canvas, Drawing, News, Note, NoteState, OpenRound, Rect, Round } from './api'
import { type Clock, whenText } from './time'

export const grouped = (n: number): string => String(Math.round(n)).replace(/\B(?=(\d{3})+$)/g, ',')

/** `3 screens`, `1 screen`. */
export const count = (n: number, one: string, many = `${one}s`): string => `${grouped(n)} ${n === 1 ? one : many}`
/** What sends them, on a button: the most it can say first. */
export const sendWords = (notes: number): string[] => [
  `Send ${count(notes, 'note')}`,
  ...(notes < 10 ? [] : [`Send all ${grouped(notes)}`]),
  `Send ${grouped(notes)}`,
]
export const screens = (n: number): string => count(n, 'screen')
export const canvases = (n: number): string => count(n, 'canvas', 'canvases')

const ordinal = (n: number): string => {
  const [ten, one] = [n % 100, n % 10]
  if (ten > 10 && ten < 14) return `${n}th`
  return `${n}${one === 1 ? 'st' : one === 2 ? 'nd' : one === 3 ? 'rd' : 'th'}`
}

/** `2`, `2 and 5`, `2, 5 and 7`. */
export const listed = (all: readonly (string | number)[]): string =>
  all.length < 2 ? all.join('') : `${all.slice(0, -1).join(', ')} and ${all[all.length - 1]}`
export const capital = (words: string): string => words.charAt(0).toUpperCase() + words.slice(1)

// ── A canvas ────────────────────────────────────────────────────────────────

/** `8 screens · 14:12`; while it is being drawn, `now`. */
export function canvasLine(c: Canvas, clock: Clock | null, now: number): string {
  const when = c.open?.status === 'drawing' ? 'now' : whenText(clock, c.updatedAt, now)
  return `${c.count ? screens(c.count) : 'No screens yet'} · ${when}`
}

/** Who hears the notes, under the conversation's title. */
export function agentLine(agent: Agent | null, drawing = false): string {
  if (!agent) return 'No agent hears your notes'
  const what = drawing ? 'drawing now' : 'your notes reach it'
  return agent.harness ? `${agent.harness} · ${what}` : capital(what)
}
export const agentName = (agent: Agent | null): string => agent?.title ?? (agent ? 'A chat' : 'Nobody')

// ── What is new ─────────────────────────────────────────────────────────────

/** `2 new screens`, `2 screens changed`. */
function changedText(n: number, round: Round | null): string {
  if (round?.changed.length && round.changed.every((c) => c.what === 'new')) return count(n, 'new screen')
  return n ? `${screens(n)} changed` : 'No screen changed'
}

/** Every round it has is new: nobody opened it yet. */
const unopened = (c: Canvas, news: News): boolean => c.count > 0 && c.last?.round === news.rounds

/** `Your 3 notes are done`. */
export function newsTitle(c: Canvas, news: News): string {
  const { last } = c
  if (news.questions)
    return news.questions === 1 ? 'The agent asks you something' : `${news.questions} questions for you`
  if (unopened(c, news)) return `New: ${screens(c.count)}`
  if (news.rounds > 1) return `${news.rounds} rounds are done`
  if (last?.round !== news.round) return 'There is something new'
  if (last.kind === 'notes' && last.notes) {
    if (last.answered < last.notes) return `${last.answered} of your ${last.notes} notes are done`
    return last.notes === 1 ? 'Your note is done' : `Your ${last.notes} notes are done`
  }
  return capital(changedText(news.boards, last))
}

export const newsLine = (c: Canvas, news: News): string => {
  if (unopened(c, news)) return c.title
  const what = changedText(news.boards, news.rounds === 1 ? c.last : null)
  const end = /[.!?…]$/.test(c.title) ? '' : '.'
  return what === newsTitle(c, news) ? c.title : `${c.title}${end} ${what}.`
}

/** `Drawing the 4th of 6 screens`. */
export function openLine(round: Round): string {
  if (round.status === 'sent') {
    if (round.stuck) return `No answer yet to ${round.notes === 1 ? 'your note' : `your ${round.notes} notes`}`
    return round.notes === 1 ? '1 note waits for the agent' : `${round.notes} notes wait for the agent`
  }
  if (round.stuck) return 'The agent has been quiet for a while'
  const at = round.steps.findIndex((s) => s.state === 'drawing')
  if (at >= 0) return `Drawing the ${ordinal(at + 1)} of ${screens(round.steps.length)}`
  const drawn = round.steps.filter((s) => s.state === 'done').length
  if (round.steps.length) return `${drawn} of ${screens(round.steps.length)} drawn`
  if (round.notes) return `Drawing, ${round.answered} of ${count(round.notes, 'note')} done`
  return 'Drawing'
}

/** Who has a round on its way, and whether they began. */
export function roundWithTitle(agent: Agent | null, { round, notes }: OpenRound): string {
  if (!agent) return `${count(notes.length, 'note')} sent`
  if (round.status === 'drawing') return `${agentName(agent)} is drawing`
  return notes.length === 1 ? `Your note is with ${agentName(agent)}` : `Your notes are with ${agentName(agent)}`
}

/** While its first screens are drawn: `Drawing, 1 of 4`. */
export function bornLine({ boards }: Drawing): string {
  if (!boards.length) return 'Planning its screens'
  return `Drawing, ${grouped(boards.filter((b) => b.state === 'ready').length)} of ${grouped(boards.length)}`
}

/** A computer's screen takes the room of two phones. */
const wide = (board: Rect | undefined): boolean => !!board && board.w > board.h * 0.9

/** A round's screens as small blocks, in the order they are drawn. */
export function openBlocks(round: Round, boards: readonly (Rect & { id: string })[]): Block[] {
  if (!round.steps.length) {
    return Array.from({ length: Math.max(1, round.notes) }, (_, i) => ({
      state: i < round.answered ? 'done' : i === round.answered && round.status === 'drawing' ? 'doing' : 'todo',
    }))
  }
  return round.steps.map((s) => ({
    state: s.state === 'done' ? 'done' : s.state === 'drawing' ? 'doing' : 'todo',
    ...(wide(boards.find((b) => b.id === s.board)) ? { w: 2 } : {}),
  }))
}

/** Why a round has no answer yet, as far as is known, and what comes of it. */
export function stuckText(round: Round, agent: Agent, clock: Clock | null, now: number): string {
  const [name, sent] = [agentName(agent), round.status === 'sent']
  if (round.busySince !== null) {
    const since = clock ? ` since ${whenText(clock, round.busySince, now)}` : ''
    return `${name} has been busy with something else${since}. It reads your notes when that ends.`
  }
  return sent ? `${name} was told, and hasn’t read them. It may have stopped.` : `${name} may have stopped.`
}

/** What a screen reader says for them. */
export const blocksLabel = (round: Round): string =>
  round.steps.length
    ? `${round.steps.filter((s) => s.state === 'done').length} of ${screens(round.steps.length)} are drawn`
    : `${round.answered} of ${count(round.notes, 'note')} answered`

// ── A round ─────────────────────────────────────────────────────────────────

/** Under a round's title in the strip: `4 screens`, `2 new screens`, `3 notes, done`. */
export function roundLine(round: Round): string {
  const { status, kind, notes, answered, changes } = round
  if (status === 'stopped') return 'Stopped'
  if (status === 'sent') return round.stuck ? 'No answer yet' : `${count(notes, 'note')}, waiting`
  if (status === 'drawing') {
    if (kind === 'notes' && notes) return `${answered} of ${count(notes, 'note')} done`
    const done = round.steps.filter((s) => s.state === 'done').length
    return round.steps.length ? `${done} of ${screens(round.steps.length)}` : 'Drawing'
  }
  if (kind === 'notes' && notes) return `${count(notes, 'note')}, done`
  if (round.round === 1) return screens(changes)
  return changedText(changes, round)
}

/** What was asked for, unless the title says it all already: with none given, it is the beginning of the words. */
export const aboutOf = (round: Round | undefined | null): string | null =>
  round?.about && !round.about.startsWith(round.title.replace(/…$/, '')) ? round.about : null

/** What a round changed, over its answers: `2 screens changed`. */
export const roundTitle = (round: Round): string => capital(changedText(round.changes, round))

// ── A note ──────────────────────────────────────────────────────────────────

const NOTE_WORDS: Record<NoteState, string> = {
  draft: 'Not sent',
  waiting: 'Waiting',
  doing: 'Drawing',
  done: 'Done',
  asked: 'Asks you',
  not_answered: 'Not answered',
}
export const noteWord = (note: Note): string => NOTE_WORDS[note.state]
export const noteTone = (note: Note): Tone =>
  note.state === 'asked' ? 'attention' : note.state === 'not_answered' ? 'warning' : 'muted'

/** How a pin says it: a question back is a note nobody finished. */
export const pinState = (note: Note): PinState =>
  note.state === 'asked' || note.state === 'not_answered' ? 'waiting' : note.state

/** Where it points: a screen's name, or the whole canvas. */
/** Over, with nothing drawn and nothing asked: there is nothing to say of it, and it is in no list. */
export const isBlank = (r: Round): boolean =>
  (r.status === 'done' || r.status === 'stopped') && r.kind !== 'brought' && !r.changes && !r.notes && !r.about

export const noteWhere = (note: Note): string => note.boardTitle ?? 'The whole canvas'

/** A note's beginnings, for one who would rather tap than type. */
export const beginnings = (other: string | null): string[] => [
  'Make it bigger',
  'Fewer words',
  'Show me two ways',
  ...(other ? [`Like the ${other} screen`] : []),
]

// ── What went wrong ─────────────────────────────────────────────────────────

/** What each code means for the person, and what to do about it. */
export const CODES: Record<string, string> = {
  bad_answer: 'The answer made no sense. Update the canvas worker, then try again',
  bad_package: 'What arrived can’t be taken in. Ask whoever sent it to send it again',
  bad_request: 'The canvas worker can’t use it as it is. Change it, then try again',
  broken_canvas: 'Its file can’t be read. Ask an agent to repair it',
  busy: 'The engine is busy. Try again in a moment',
  changed_meanwhile: 'Somebody changed it a moment ago. Look at it again, then try once more',
  connection_lost: 'The connection was lost. Try again',
  disk: 'The engine can’t write to its disk. Make room there, then try again',
  dropped: 'Its pictures aren’t here any more. Newer rounds can still come back',
  forbidden: 'This isn’t allowed here. See what the canvas worker may do, then try again',
  function_not_found: 'The canvas worker on this engine is older than this app. Update it, then try again',
  no_room: 'Whoever sent it has no room left here. Delete one of their canvases, then try again',
  not_connected: 'The engine is not connected. Try again when it is',
  not_found: 'It isn’t there any more. Go back and open it again',
  notes_wait: 'The agent has notes to read first. Try again once it has',
  offline: 'Something this needs isn’t running on the engine. Start it, then try again',
  round_open: 'A round is being drawn. Try again once it is done',
  timeout: 'No answer came in time. Try again',
  // These two are no code of the worker, which says `too_big`: too many are another thing to do than too long.
  too_many_drafts: 'A canvas keeps 500 notes at the most. Send these first, then add this one',
  too_many_sent: 'The agent has 500 notes to read. Try again once it has',
  too_big: 'It is too long or too large. Make it smaller, then try again',
  unsupported: 'This kind of file can’t be used. Try another one',
}

const codeOf = (error: unknown): string => {
  const code = (error as { code?: unknown } | null)?.code
  return typeof code === 'string' ? code : ''
}

/** An error as a person reads it: never in the worker's own words, which are for an agent. */
export const why = (error: unknown): string =>
  CODES[codeOf(error)] ?? 'Something went wrong on the engine. Try again in a moment'

/** The same error with another code when it is `too_big`. */
export const tooMany = (error: unknown, code: 'too_many_drafts' | 'too_many_sent'): unknown =>
  codeOf(error) === 'too_big' ? { code } : error

/** Nobody knows whether it was done: its answer was lost on the way. */
export const isLost = (error: unknown): boolean => ['timeout', 'connection_lost'].includes(codeOf(error))
/** A note that isn't among those to send any more: it went, or somebody took it off. */
export const isGone = (error: unknown): boolean => ['not_found', 'bad_request'].includes(codeOf(error))
