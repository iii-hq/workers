/**
 * Pure parsing for `harness::ask` calls: what the ask card draws. No React,
 * no host.
 *
 * The shapes come from ade/web/src/lib/sessions/entry-mapper.ts:
 * - `message.input` is the model's arguments: the agent_call `payload`
 *   for a wrapped call (plus `_streaming` while it streams), the raw
 *   arguments for a native call, and `undefined` on a paged-out
 *   (`unloaded`) row.
 * - `message.output` is `functionResultOutput`: `{ content, details }` for a
 *   result (the relayed envelope may also carry `terminate`), and
 *   `{ error: { kind, message, details, content } }` for an `is_error` one
 *   (a refused ask). It is absent while the call runs.
 *
 * The questions come from the result `details` (`ask::awaiting_result`):
 * the copy the harness validated and showed. `input` is not read. It is the
 * unvalidated model copy, and it can be missing or still streaming while the
 * result is already on record.
 */

import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'

export interface AskOptionView {
  label: string
  description?: string
  recommended?: boolean
}

export interface AskQuestionView {
  header: string
  question: string
  multiSelect: boolean
  /** None on a free-text question: the person types the answer. */
  options: AskOptionView[]
  /** `false` on a question that takes only its options. Both come only on a
   *  harness worker's card (`harness::ask::open`). */
  freeText?: false
}

export interface AskView {
  /** The function-call id of the ask. */
  questionId: string
  sessionId: string
  /** The turn that asked; a later turn does not settle the question. */
  turnId: string
  questions: AskQuestionView[]
  about?: { ticket?: string; blocks?: string[]; class?: string; why?: string }
}

/** The only `details.status` an accepted ask records. */
const AWAITING_ANSWER = 'awaiting_answer'

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** A string that is not empty or whitespace, as the harness validates. */
function isText(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0
}

function parseOption(value: unknown): AskOptionView | null {
  if (!isRecord(value) || !isText(value.label)) return null
  const { label, description } = value
  if (description != null && typeof description !== 'string') return null
  return {
    label,
    ...(description ? { description } : {}),
    ...(value.recommended === true ? { recommended: true } : {}),
  }
}

function parseQuestion(value: unknown): AskQuestionView | null {
  if (!isRecord(value) || !isText(value.header) || !isText(value.question)) {
    return null
  }
  // Always present in `details`; `false` is the schema default.
  const multiSelect = value.multi_select ?? false
  if (typeof multiSelect !== 'boolean') return null
  const freeText = value.free_text !== false
  if (!Array.isArray(value.options) || (value.options.length === 0 && !freeText)) return null
  const options: AskOptionView[] = []
  for (const raw of value.options) {
    const option = parseOption(raw)
    if (!option) return null
    options.push(option)
  }
  return {
    header: value.header,
    question: value.question,
    multiSelect,
    options,
    ...(freeText ? {} : { freeText: false as const }),
  }
}

/**
 * The card for a settled, accepted `harness::ask` call, or `null` (fall
 * through) for a running call with no output, an error output, a missing or
 * unknown `details.status`, or malformed ids or questions.
 */
export function parseAsk(message: Pick<FunctionCallMessage, 'output'>): AskView | null {
  const { output } = message
  if (!isRecord(output) || 'error' in output) return null
  const details = unwrapEnvelope(output)
  if (!isRecord(details) || details.status !== AWAITING_ANSWER) return null
  const { question_id, session_id, turn_id, questions } = details
  if (!isText(question_id) || !isText(session_id) || !isText(turn_id)) {
    return null
  }
  if (!Array.isArray(questions) || questions.length === 0) return null
  const parsed: AskQuestionView[] = []
  for (const raw of questions) {
    const question = parseQuestion(raw)
    if (!question) return null
    parsed.push(question)
  }
  return {
    questionId: question_id,
    sessionId: session_id,
    turnId: turn_id,
    questions: parsed,
    ...(isRecord(details.about) ? { about: details.about as AskView['about'] } : {}),
  }
}

/** Longest question text shown whole; longer context folds behind Show more. */
export const DETAIL_FOLD_CHARS = 240

/** Shortest text that splits at a sentence end when it holds no question mark. */
const SPLIT_SENTENCE_CHARS = 160

/**
 * A question's heading and the context after it. Agents often lead with the
 * question and follow it with a paragraph ("Build this? You get: ..."), so the
 * first `?` followed by more text ends the heading. Text with no `?` splits at
 * its first sentence end only when it is long; a short question stays whole.
 */
export function splitQuestion(text: string): { lead: string; detail: string } {
  const trimmed = text.trim()
  const asked = /^([^?]*\?)\s+(\S[\s\S]*)$/.exec(trimmed)
  if (asked) return { lead: asked[1], detail: asked[2] }
  if (trimmed.length >= SPLIT_SENTENCE_CHARS) {
    const sentence = /^(.+?[.!])\s+([A-Z0-9§"'(][\s\S]*)$/.exec(trimmed)
    if (sentence) return { lead: sentence[1], detail: sentence[2] }
  }
  return { lead: trimmed, detail: '' }
}

/** Fewest `;`-separated parts before a one-paragraph detail reads as a list. */
const LIST_MIN_PARTS = 3

/** Brackets a list item must close; code split at `;` leaves them open. */
const BRACKETS: Record<string, string> = { ')': '(', ']': '[', '}': '{' }

/** Whether every bracket in `text` closes in order. */
function balanced(text: string): boolean {
  const open: string[] = []
  for (const char of text) {
    if (char === '(' || char === '[' || char === '{') open.push(char)
    else if (char in BRACKETS && open.pop() !== BRACKETS[char]) return false
  }
  return open.length === 0
}

/** Statement syntax no inventory item carries: assignment and comparison,
 *  blocks, arrows, `&&` / `||`, `++` and an empty call `()`. (`<area>` is
 *  an inventory placeholder, so angle brackets are fine.) */
const CODE_TOKENS = /[={}]|&&|\|\||\+\+|\(\)/

/**
 * The detail as lines. Agents often pack an inventory into one paragraph
 * ("You get: a.md; b.md x14; c.md, all in ~/x"), which clamps to a wall of
 * paths. Three or more `;`-separated parts become one line each, a leading
 * "Label:" its own line.
 *
 * Code keeps its semicolons: `for (i = 0; i < n; i++)` or `a = 1; b = 2;
 * c = 3` must not turn into bullets. So a list needs every part to close its
 * brackets and carry no statement syntax, and anything in backticks stays
 * prose. Text the agent already broke into lines stays as it is (code
 * usually ends its lines with one `;`; an inventory packs several into one).
 */
export function detailLines(detail: string): { label: string; items: string[] } | null {
  if (detail.includes('\n') || detail.includes('`')) return null
  const parts = detail
    .split(/;\s+/)
    .map((part) => part.trim().replace(/;$/, ''))
    .filter(Boolean)
  if (parts.length < LIST_MIN_PARTS) return null
  if (parts.some((part) => !balanced(part) || CODE_TOKENS.test(part))) return null
  const labelled = /^([^:]{1,40}):\s+(\S.*)$/.exec(parts[0])
  if (labelled) {
    parts[0] = labelled[2]
    return { label: `${labelled[1]}:`, items: parts }
  }
  return { label: '', items: parts }
}

/**
 * What the card holds for one question; `formatAnswer` takes one per
 * question, by position.
 *
 * - `picked`: the option labels the user ticked, in any (click) order. A
 *   single-select holds at most one; if it holds more, the first in
 *   option order counts. A label that is not one of the question's options
 *   is ignored.
 * - `other`: the free-text "Other" field as typed (a single-line input).
 *   On a single-select a non-blank `other` replaces the pick, so the card
 *   clears `other` when the user ticks an option, and clears `picked`
 *   when they choose Other.
 * - `skipped`: the user chose not to answer this question. It counts as
 *   answered for sending, with `SKIPPED_ANSWER` as the answer, whatever
 *   `picked` and `other` hold.
 */
export interface AskSelection {
  picked: readonly string[]
  other?: string
  skipped?: boolean
}

/** The answer line a skipped question sends (`Header: (skipped)`). The
 *  harness tells the model what it means (ask.rs `AWAITING_TEXT`). */
export const SKIPPED_ANSWER = '(skipped)'

/** Longest question lead a dismissal names, in characters. */
const DISMISS_LEAD_MAX = 120

/** The question itself, without the context after it: up to the first `?`
 *  that more text follows, whitespace collapsed, at most `DISMISS_LEAD_MAX`
 *  characters. */
function questionLead(question: string): string {
  const flat = question.split(/\s+/).filter(Boolean).join(' ')
  const at = flat.indexOf('? ')
  const lead = [...(at === -1 ? flat : flat.slice(0, at + 1))]
  if (lead.length <= DISMISS_LEAD_MAX) return lead.join('')
  return `${lead.slice(0, DISMISS_LEAD_MAX - 1).join('').trimEnd()}…`
}

/**
 * The message "Let the agent decide" sends instead of answers. It names the
 * card's questions, so an agent with several cards open knows which one the
 * person left to it. The harness builds the same text (ask_store.rs
 * `dismiss_text`) when the card has an ask entry; keep the two in step.
 */
export function dismissText(view: Pick<AskView, 'questions'>): string {
  const lines = view.questions.map((q) => `- ${q.header.trim()}: "${questionLead(q.question)}"\n`).join('')
  return `I dismissed your question card without answering it:\n${lines}Go on with your best judgement on these; ask again later only if you really must.`
}

export function recommendedSelection(question: AskQuestionView): AskSelection {
  return { picked: question.options.filter((option) => option.recommended).map((option) => option.label) }
}

export function mayDismiss(view: AskView): boolean {
  return ['scope', 'routine', 'run_health'].includes(view.about?.class ?? 'scope')
}

export interface AskAnswer {
  header: string
  choice?: string
  choices?: string[]
  other?: string
  skipped?: boolean
}

/** Both delivery paths use option order and trimmed free text. */
export function structuredAnswers(view: AskView, selections: readonly AskSelection[]): AskAnswer[] | null {
  if (view.questions.length === 0) return null
  const answers: AskAnswer[] = []
  for (const [index, question] of view.questions.entries()) {
    const selection = selections[index]
    if (!selection) return null
    const header = question.header
    if (selection.skipped) {
      answers.push({ header, skipped: true })
      continue
    }
    const other = question.freeText === false ? '' : (selection.other?.trim() ?? '')
    const picked = question.options.map((option) => option.label).filter((label) => selection.picked.includes(label))
    if (!other && picked.length === 0) return null
    answers.push(
      question.multiSelect
        ? { header, ...(picked.length ? { choices: picked } : {}), ...(other ? { other } : {}) }
        : { header, ...(other ? { other } : { choice: picked[0] }) },
    )
  }
  return answers
}

/** Exact text used by the pre-deploy card and by harness::ask::answer. */
export function formatAnswer(view: AskView, selections: readonly AskSelection[]): string | null {
  const answers = structuredAnswers(view, selections)
  return (
    answers
      ?.map((answer) => {
        const text = answer.skipped
          ? SKIPPED_ANSWER
          : (answer.choice ?? [...(answer.choices ?? []), ...(answer.other ? [answer.other] : [])].join(', '))
        return `${answer.header}: ${text}`
      })
      .join('\n') ?? null
  )
}

export interface AskEntry {
  session_id: string
  question_id: string
  state: 'open' | 'answering' | 'answered' | 'dismissed' | 'withdrawn' | 'expired'
  answers?: AskAnswer[]
  answer_text?: string
  about?: AskView['about']
  by?: { channel: string; user?: string }
  outcome?: string
}

/** A complete successful list is required before using the legacy composer. */
export async function readAskEntry(
  iii: Pick<Host['iii'], 'call'>,
  sessionId: string,
  questionId: string,
): Promise<AskEntry | null> {
  let cursor: string | undefined
  do {
    const reply = await iii.call(
      'harness::ask::list',
      {
        session_id: sessionId,
        limit: 200,
        ...(cursor ? { cursor } : {}),
      },
      { timeoutMs: 5000 },
    )
    if (!isRecord(reply) || !Array.isArray(reply.entries)) throw new Error('Could not read the question.')
    const entry = reply.entries.find(
      (row: unknown) => isRecord(row) && row.session_id === sessionId && row.question_id === questionId,
    )
    if (entry) {
      if (!['open', 'answering', 'answered', 'dismissed', 'withdrawn', 'expired'].includes(entry.state)) {
        throw new Error('Could not read the question state.')
      }
      return entry as AskEntry
    }
    cursor = typeof reply.cursor === 'string' && reply.cursor ? reply.cursor : undefined
  } while (cursor)
  return null
}

/** `deliver_to` of the card a `harness::spawn` past the day's limit waits on. */
const HELD_SPAWN = 'harness::spawn'

/** The call of a spawn that runs. Call ids are unique in their chat only. */
export type SpawnCall = { callId: string; sessionId?: string }

/**
 * The open card a held spawn waits on. The harness opens it itself, so no
 * `harness::ask` call in the chat carries it. `null` when there is none.
 */
export async function readHeldSpawn(
  iii: Pick<Host['iii'], 'call'>,
  { callId, sessionId }: SpawnCall,
): Promise<AskView | null> {
  let cursor: string | undefined
  do {
    const reply = await iii.call(
      'harness::ask::list',
      { state: 'open', limit: 200, ...(cursor ? { cursor } : {}) },
      { timeoutMs: 5000 },
    )
    if (!isRecord(reply) || !Array.isArray(reply.entries)) throw new Error('Could not read the question.')
    for (const row of reply.entries as unknown[]) {
      if (!isRecord(row) || row.deliver_to !== HELD_SPAWN) continue
      if (!isRecord(row.permission) || row.permission.tool_use_id !== callId) continue
      if (sessionId && row.session_id !== sessionId) continue
      const { question_id, session_id, turn_id } = row
      if (!isText(question_id) || !isText(session_id) || !isText(turn_id)) return null
      const questions = Array.isArray(row.questions) ? row.questions.map(parseQuestion) : []
      if (questions.length === 0 || questions.includes(null)) return null
      return {
        questionId: question_id,
        sessionId: session_id,
        turnId: turn_id,
        questions: questions as AskQuestionView[],
        ...(isRecord(row.about) ? { about: row.about as AskView['about'] } : {}),
      }
    }
    cursor = typeof reply.cursor === 'string' && reply.cursor ? reply.cursor : undefined
  } while (cursor)
  return null
}

/** The task of a spawn's arguments as text: a string, or a message's text blocks. */
export function spawnTask(input: unknown): string | null {
  const args = unwrapEnvelope(input)
  const task = isRecord(args) ? args.task : undefined
  if (isText(task)) return task
  const blocks: unknown[] = isRecord(task) && Array.isArray(task.content) ? task.content : []
  const texts = blocks.flatMap((block) => (isRecord(block) && isText(block.text) ? [block.text] : []))
  return texts.length > 0 ? texts.join('\n') : null
}

/**
 * Look for the card of a running spawn now, on `read`, and whenever the
 * harness asks something. `onFound` gets the card, or `failed` when it could
 * not be looked up; the newest look wins, and the first card ends it. Then
 * `settled` once that card has its answer: the spawn goes on. An answer that
 * overtakes the look for its card counts too.
 */
export function watchHeldSpawn(
  iii: Pick<Host['iii'], 'call'> & AskSessionIii,
  call: SpawnCall,
  scope: string,
  onFound: (found: AskView | 'failed' | 'settled' | null) => void,
): { read: () => void; stop: () => void } {
  let latest = 0
  let card: AskView | null = null
  let done = false
  const answered = new Set<string>()
  const read = () => {
    if (done) return
    const request = ++latest
    const found = (next: AskView | 'failed' | null) => {
      if (done || request !== latest) return
      if (next !== null && next !== 'failed') {
        done = true
        card = next
        if (answered.has(`${next.sessionId}/${next.questionId}`)) return onFound('settled')
      }
      onFound(next)
    }
    readHeldSpawn(iii, call).then(found, () => found('failed'))
  }
  const handler = `iii::harness-ui::held-spawn::${scope}`
  const settled = (event: unknown) => {
    if (!isRecord(event)) return
    if (!card) answered.add(`${event.session_id}/${event.question_id}`)
    else if (event.question_id === card.questionId && event.session_id === card.sessionId) onFound('settled')
  }
  const offs = [
    iii.on(handler, read),
    iii.observe({ function_id: 'harness::on-ask' }, `${handler}::${iii.browserId}`),
    iii.on(`${handler}::settled`, settled),
    iii.observe({ function_id: 'harness::on-ask-settled' }, `${handler}::settled::${iii.browserId}`),
  ]
  read()
  return {
    read,
    stop: () => {
      done = true
      card = null
      for (const off of offs.reverse()) off()
    },
  }
}

/** What became of a card: the answer was sent, or it was dismissed. */
export type AskOutcome = 'answered' | 'dismissed'

/**
 * The settled cards of a session, from `harness::ask::settlements`
 * (`{ settlements: [{ question_id, outcome, settled_at }] }`), keyed by
 * question id. `undefined` when the reply cannot be read (an older harness
 * without the function, a failed call): nothing is known, so every card
 * stays open, which is better than closing a question that still needs an
 * answer.
 */
export function settlementsOf(reply: unknown): ReadonlyMap<string, AskOutcome> | undefined {
  if (!isRecord(reply) || !Array.isArray(reply.settlements)) return undefined
  const settled = new Map<string, AskOutcome>()
  for (const row of reply.settlements) {
    if (!isRecord(row) || !isText(row.question_id)) continue
    if (row.outcome === 'answered' || row.outcome === 'dismissed') {
      settled.set(row.question_id, row.outcome)
    }
  }
  return settled
}

/**
 * Where the session stands, as far as the card can read it from a verbose
 * `harness::status` reply: the current turn, its step, and the text of every
 * message parked in its queue. `null` is a session with no turn record (it
 * expired, or there never was one); `undefined` is unknown (not read yet, a
 * failed call, or a shape the card cannot read).
 */
export interface TurnPosition {
  turnId: string
  step: number
  queuedTexts: readonly string[]
}
export type CurrentTurn = TurnPosition | null | undefined

export function turnPositionOf(report: unknown): CurrentTurn {
  if (report === null) return null
  if (!isRecord(report) || !isText(report.turn_id)) return undefined
  const step = typeof report.step === 'number' && Number.isFinite(report.step) ? report.step : 0
  const queuedTexts: string[] = []
  if (Array.isArray(report.queued)) {
    for (const row of report.queued) {
      const text = queuedTextOf(row)
      if (text !== null) queuedTexts.push(text)
    }
  }
  return { turnId: report.turn_id, step, queuedTexts }
}

/** The text blocks of a queued row's message, joined with newlines. */
function queuedTextOf(row: unknown): string | null {
  if (!isRecord(row) || !isRecord(row.message) || !Array.isArray(row.message.content)) {
    return null
  }
  const parts: string[] = []
  for (const block of row.message.content) {
    if (isRecord(block) && block.type === 'text' && typeof block.text === 'string') {
      parts.push(block.text)
    }
  }
  return parts.join('\n')
}

/**
 * Whether the chat moved past the turn that asked. Only a hint on an open
 * card ("you can still answer"): a later turn is no proof the question was
 * answered, which is exactly why settlement, not the turn, closes a card.
 */
export function movedOn(view: AskView, turn: CurrentTurn): boolean {
  return turn === null || (turn !== undefined && turn.turnId !== view.turnId)
}

/**
 * Whether a Send reached the session: `compose` returns nothing, and the
 * composer drops a submit while it is blocked (no model chosen), leaving
 * the text as a draft. Read against where the session stood when the card
 * sent (`before`) and a status read after it (`after`), the message landed
 * when
 * - it is parked in the queue (sent while a step streamed), or
 * - the session is on another turn (it seeded a new one), or
 * - the same turn stepped on (it drained into a running turn).
 * An unknown read after proves nothing; without a position before, only
 * the queue can tell.
 */
export function sendLanded(before: CurrentTurn, after: CurrentTurn, text: string): boolean {
  if (after === undefined) return false
  if (after === null) return false
  if (after.queuedTexts.includes(text)) return true
  if (before === undefined) return false
  if (before === null) return true
  return after.turnId !== before.turnId || after.step > before.step
}

/**
 * Where the card's own Send (or Dismiss) stands:
 * - `idle`: nothing sent from this card;
 * - `sending`: the text went to the composer and the card is re-reading
 *   the session;
 * - `unconfirmed`: the last of those reads still showed nothing landed;
 * - `failed`: the answer request or legacy composer failed.
 */
export type SendPhase = 'idle' | 'sending' | 'unconfirmed' | 'failed'

/**
 * What the card shows:
 * - `open`: takes an answer;
 * - `sending`: waiting for the send to land, with the buttons disabled so
 *   nothing goes out twice;
 * - `answered`: read-only, the answer was sent;
 * - `dismissed`: read-only, dismissed without an answer;
 * - `not-sent`: takes an answer again; the composer most likely kept the
 *   text as a draft;
 * - `failed`: takes an answer again after a failed send.
 */
export type AskCardState = 'open' | 'sending' | 'answered' | 'dismissed' | 'withdrawn' | 'not-sent' | 'failed'

/**
 * The card's state. Only a settlement closes it: this card's own confirmed
 * Send or Dismiss, or one recorded earlier (another tab, before a reload).
 * The session moving to a later turn does not: the person may have said
 * something else, and the question still needs its answer.
 */
export function askCardState(
  settlement: AskOutcome | undefined,
  phase: SendPhase,
  entry?: AskEntry | null,
): AskCardState {
  if (entry) {
    if (entry.state === 'answered' || entry.state === 'dismissed' || entry.state === 'withdrawn') return entry.state
    if (entry.state === 'answering') return 'sending'
  } else if (settlement !== undefined) return settlement
  switch (phase) {
    case 'sending':
      return 'sending'
    case 'unconfirmed':
      return 'not-sent'
    case 'failed':
      return 'failed'
    case 'idle':
      return 'open'
  }
}

/**
 * The slice of `host.iii` the card listens with: per-tab handlers and
 * engine observers.
 */
export interface AskSessionIii {
  browserId: string
  on(functionId: string, handler: (payload: unknown) => void): () => void
  observe(source: { function_id: string; filters?: Record<string, unknown> }, target: string): () => void
}

/**
 * What changed in the card's session:
 * - `settlements`: the session's settlement row was written (a card here or
 *   in another tab or window was answered or dismissed);
 * - `turn`: a turn of the session started or ended (the person said
 *   something else, the card's own answer seeded a turn, the agent replied).
 */
export type AskSessionChange = 'settlements' | 'turn' | 'ask'

const TURN_EVENT_FNS = ['harness::on-turn-started', 'harness::on-turn-completed'] as const
const HANDLER_FN = 'iii::harness-ui::ask'

/**
 * Hear about the card's session as it changes, from any tab: observes the
 * harness ask events and legacy `harness::ask::settle` calls, plus
 * `harness::on-turn-started` / `on-turn-completed` for its turns. Without
 * this an open card only re-read on mount, visibility and focus, so a card
 * answered in another tab kept a live Send here, and the "chat moved on"
 * note waited for a reload.
 *
 * `scope` keeps two mounts of the same card (two panes showing the chat)
 * on separate handlers, so either one's teardown leaves the other's alone.
 * Returns the disposer of every handler and observer.
 */
export function watchAskSession(
  iii: AskSessionIii,
  sessionId: string,
  scope: string,
  onChange: (change: AskSessionChange) => void,
): () => void {
  const offs: (() => void)[] = []
  // `on()` appends `::<browserId>` itself; the observer's target repeats it
  // to address the same handler.
  const listen = (kind: AskSessionChange, accept: (event: unknown) => boolean) => {
    const fn = `${HANDLER_FN}-${kind}::${scope}`
    offs.push(
      iii.on(fn, (event) => {
        if (accept(event)) onChange(kind)
      }),
    )
    return `${fn}::${iii.browserId}`
  }

  const settlementsTarget = listen(
    'settlements',
    (event) => !isRecord(event) || event.session_id === undefined || event.session_id === sessionId,
  )
  offs.push(
    iii.observe(
      {
        function_id: 'harness::ask::settle',
        filters: { 'input.session_id': { $eq: sessionId } },
      },
      settlementsTarget,
    ),
  )

  const askTarget = listen('ask', (event) => isRecord(event) && event.session_id === sessionId)
  for (const function_id of ['harness::on-ask', 'harness::on-ask-settled']) {
    offs.push(iii.observe({ function_id, filters: { 'input.session_id': { $eq: sessionId } } }, askTarget))
  }

  const turnTarget = listen(
    'turn',
    (event) => !isRecord(event) || event.session_id === undefined || event.session_id === sessionId,
  )
  for (const function_id of TURN_EVENT_FNS) {
    offs.push(iii.observe({ function_id, filters: { 'input.session_id': { $eq: sessionId } } }, turnTarget))
  }

  return () => {
    for (const off of offs.splice(0).reverse()) off()
  }
}
