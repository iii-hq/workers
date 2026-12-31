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

/**
 * Trims what Rust's `trim` does. JavaScript's own keeps U+0085 and takes U+FEFF,
 * so a delivered answer read as another one than the page had sent.
 */
function trimAsHarness(text: string): string {
  return text.replace(ENDS, '')
}
const SPACE = '[\\t-\\r \\x85\\xa0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+'
const ENDS = new RegExp(`^${SPACE}|${SPACE}$`, 'g')

/** The answers as `harness::ask::answer` takes them: option order, trimmed free text. */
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
    const other = question.freeText === false ? '' : trimAsHarness(selection.other ?? '')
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

/** The text the agent reads for these answers; `null` while one is missing. */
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
  /** Epoch milliseconds, by the harness's clock. */
  asked_at?: number
  /** The card object of a private card (`secret-ask.ts`). */
  secret?: unknown
  /** Why a withdrawn card was withdrawn, when that is known. */
  withdraw?: { reason?: string }
}

/** `null` only after a complete, successful list without the question. */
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
 * Where the card's own Send (or Dismiss) stands:
 * - `idle`: nothing sent from this card;
 * - `sending`: the answer is on its way;
 * - `failed`: the call failed.
 */
export type SendPhase = 'idle' | 'sending' | 'failed'

/**
 * What the card shows:
 * - `open`: takes an answer;
 * - `sending`: waiting for the harness, with the buttons disabled so
 *   nothing goes out twice;
 * - `answered`: read-only, the answer was sent;
 * - `dismissed`: read-only, dismissed without an answer;
 * - `failed`: takes an answer again after a failed send.
 */
export type AskCardState = 'open' | 'sending' | 'answered' | 'dismissed' | 'withdrawn' | 'failed'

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
 * answered in another tab kept a live Send here.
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
