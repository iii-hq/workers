/**
 * The cards an agent leaves for the person (`harness::ask::list`): its own
 * questions, and the cards a harness worker opens (`harness::ask::open`) for a
 * command, a folder, a dialog in the terminal or a held message. A worker's
 * card is a question too, with one option per choice, plus an object that says
 * exactly what is asked (`permission`, `trust`, `terminal`, `held_message`).
 *
 * Everything here is read from the wire and may come from a newer or an older
 * harness: a part that cannot be read is left out, and an object that cannot
 * be read leaves the plain question, which still answers it.
 */
import { getIiiClient } from '@/lib/iii-client'

export type AskState =
  | 'open'
  | 'answering'
  | 'answered'
  | 'dismissed'
  | 'withdrawn'
  | 'expired'

export interface AskOption {
  label: string
  description?: string
  recommended?: boolean
}

export interface AskQuestion {
  header: string
  question: string
  multiSelect: boolean
  /** Takes words of the person's own beside its options. */
  freeText: boolean
  options: readonly AskOption[]
}

export interface AskAbout {
  ticket?: string
  blocks?: readonly string[]
  /** `scope` (the default), `routine`, `run_health`, `security`, … */
  class?: string
  why?: string
}

export interface AskAnswer {
  header: string
  choice?: string
  choices?: readonly string[]
  other?: string
  skipped?: boolean
}

export type MarkTone = 'info' | 'caution' | 'danger'

export interface RequestMark {
  mark: string
  tone: MarkTone
  text: string
}

export type ChoiceKind = 'allow_once' | 'allow_always' | 'deny'

export interface PermissionChoice {
  label: string
  kind: ChoiceKind
  /** `session`, `project` or `side_chat`, with `allow_always`. */
  scope?: string
  /** What an "always" keeps, as the harness's rule and in words. */
  rule?: { text: string; plain: string }
}

/** What a harness asks leave for, in full. */
export interface PermissionRequest {
  /** `shell`, `edit`, `write`, `read`, `fetch`, `search`, `mcp`, `agent`, … */
  kind: string
  /** "Bash command", "Edit file", … */
  kindLabel: string
  tool: string
  /** One sentence: "Run npm test in api". */
  plain: string
  details: Readonly<Record<string, unknown>>
  risk: readonly RequestMark[]
  choices: readonly PermissionChoice[]
  subagent?: string
}

/** A folder the harness has to trust before it starts there. */
export interface TrustRequest {
  path: string
  display: string
  found: readonly { file: string; what: string }[]
  risk: readonly RequestMark[]
}

/** A dialog that only the harness's own terminal can show. */
export interface TerminalRequest {
  reason: string
  dialog?: string
}

export interface HeldMessageChoice {
  label: string
  kind: 'deliver' | 'deliver_always' | 'decline'
}

/** A message from another conversation that waits to be let in. */
export interface HeldMessage {
  sender: string
  body: string
  /** The body is whole; when not, its end is left out. */
  complete: boolean
  linesTotal?: number
  reason: string
  choices: readonly HeldMessageChoice[]
}

export interface AskEntry {
  sessionId: string
  questionId: string
  turnId?: string
  questions: readonly AskQuestion[]
  about?: AskAbout
  askedAt?: number
  state: AskState
  answers?: readonly AskAnswer[]
  by?: { channel: string; user?: string }
  outcome?: string
  relay?: { state: string; detail?: string }
  withdraw?: { reason: string; detail?: string }
  permission?: PermissionRequest
  trust?: TrustRequest
  terminal?: TerminalRequest
  heldMessage?: HeldMessage
}

type Json = Record<string, unknown>

function record(value: unknown): Json | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Json)
    : null
}

function records(value: unknown): Json[] {
  return Array.isArray(value)
    ? value.flatMap((item) => {
        const row = record(item)
        return row ? [row] : []
      })
    : []
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value : undefined
}

const STATES: ReadonlySet<string> = new Set<AskState>([
  'open',
  'answering',
  'answered',
  'dismissed',
  'withdrawn',
  'expired',
])

/** The card still takes an answer. Past its deadline it does, until the
 *  harness says otherwise. */
export function takesAnswer(entry: Pick<AskEntry, 'state'>): boolean {
  return entry.state === 'open' || entry.state === 'expired'
}

function readQuestion(value: Json): AskQuestion | null {
  const header = text(value.header)
  const question = text(value.question)
  if (!header || !question) return null
  const options: AskOption[] = []
  for (const raw of Array.isArray(value.options) ? value.options : []) {
    const option = record(raw)
    const label = option && text(option.label)
    if (!option || !label) return null
    options.push({
      label,
      ...(text(option.description)
        ? { description: text(option.description) }
        : {}),
      ...(option.recommended === true ? { recommended: true } : {}),
    })
  }
  const freeText = value.free_text !== false
  // Nothing to choose and nothing to write: no way to answer it.
  if (options.length === 0 && !freeText) return null
  return {
    header,
    question,
    multiSelect: value.multi_select === true,
    freeText,
    options,
  }
}

function readQuestions(value: unknown): AskQuestion[] | null {
  if (!Array.isArray(value) || value.length === 0) return null
  const questions: AskQuestion[] = []
  for (const raw of value) {
    const question = record(raw) && readQuestion(raw as Json)
    if (!question) return null
    questions.push(question)
  }
  return questions
}

function readMarks(value: unknown): RequestMark[] {
  return records(record(value)?.marks).flatMap((mark) => {
    const words = text(mark.text)
    if (!words) return []
    const tone: MarkTone =
      mark.tone === 'info' || mark.tone === 'danger' ? mark.tone : 'caution'
    return [{ mark: text(mark.mark) ?? words, tone, text: words }]
  })
}

/**
 * The permission object, or nothing when a choice of it is not one of the
 * question's options: what a button sends has to be a label the harness
 * offered, so the plain question is the safe reading.
 */
function readPermission(
  value: unknown,
  questions: readonly AskQuestion[],
): PermissionRequest | undefined {
  const raw = record(value)
  const plain = raw && text(raw.plain)
  if (!raw || !plain || questions.length !== 1) return undefined
  const offered = new Set(questions[0].options.map((option) => option.label))
  const choices: PermissionChoice[] = []
  for (const choice of records(raw.choices)) {
    const label = text(choice.label)
    const kind = choice.kind
    if (!label || !offered.has(label)) return undefined
    if (kind !== 'allow_once' && kind !== 'allow_always' && kind !== 'deny')
      return undefined
    const rule = record(choice.rule)
    choices.push({
      label,
      kind,
      ...(text(choice.scope) ? { scope: text(choice.scope) } : {}),
      ...(rule
        ? {
            rule: {
              text: text(rule.text) ?? '',
              plain: text(rule.plain) ?? '',
            },
          }
        : {}),
    })
  }
  const has = (kind: ChoiceKind) => choices.some((c) => c.kind === kind)
  if (!has('allow_once') || !has('deny') || choices.length !== offered.size)
    return undefined
  const subagent = record(raw.subagent)
  return {
    kind: text(raw.kind) ?? 'other',
    kindLabel: text(raw.kind_label) ?? 'Permission',
    tool: text(raw.tool) ?? '',
    plain,
    details: record(raw.details) ?? {},
    risk: readMarks(raw.risk),
    choices,
    ...(subagent
      ? { subagent: text(subagent.name) ?? text(subagent.type) ?? 'Sub-agent' }
      : {}),
  }
}

function readTrust(value: unknown): TrustRequest | undefined {
  const raw = record(value)
  const path = raw && text(raw.path)
  if (!raw || !path) return undefined
  return {
    path,
    display: text(raw.display) ?? path,
    found: records(raw.found).flatMap((row) => {
      const file = text(row.file)
      return file ? [{ file, what: text(row.what) ?? '' }] : []
    }),
    risk: readMarks(raw.risk),
  }
}

function readTerminal(value: unknown): TerminalRequest | undefined {
  const raw = record(value)
  if (!raw) return undefined
  return {
    reason: text(raw.reason) ?? '',
    ...(text(raw.dialog) ? { dialog: text(raw.dialog) } : {}),
  }
}

function readHeldMessage(
  value: unknown,
  questions: readonly AskQuestion[],
): HeldMessage | undefined {
  const raw = record(value)
  const body = raw && typeof raw.body === 'string' ? raw.body : undefined
  if (!raw || body === undefined || questions.length !== 1) return undefined
  const offered = new Set(questions[0].options.map((option) => option.label))
  const choices: HeldMessageChoice[] = []
  for (const choice of records(raw.choices)) {
    const label = text(choice.label)
    const kind = choice.kind
    if (!label || !offered.has(label)) return undefined
    if (kind !== 'deliver' && kind !== 'deliver_always' && kind !== 'decline')
      return undefined
    choices.push({ label, kind })
  }
  const has = (kind: HeldMessageChoice['kind']) =>
    choices.some((choice) => choice.kind === kind)
  if (!has('deliver') || !has('decline') || choices.length !== offered.size)
    return undefined
  return {
    sender: text(record(raw.sender)?.name) ?? 'another conversation',
    body,
    complete: raw.complete !== false,
    ...(typeof raw.lines_total === 'number'
      ? { linesTotal: raw.lines_total }
      : {}),
    reason: text(raw.reason_text) ?? '',
    choices,
  }
}

function readAbout(value: unknown): AskAbout | undefined {
  const raw = record(value)
  if (!raw) return undefined
  const blocks = Array.isArray(raw.blocks)
    ? raw.blocks.filter((id): id is string => typeof id === 'string')
    : []
  return {
    ...(text(raw.ticket) ? { ticket: text(raw.ticket) } : {}),
    ...(blocks.length > 0 ? { blocks } : {}),
    ...(text(raw.class) ? { class: text(raw.class) } : {}),
    ...(text(raw.why) ? { why: text(raw.why) } : {}),
  }
}

function readAnswers(value: unknown): AskAnswer[] | undefined {
  if (!Array.isArray(value)) return undefined
  return records(value).map((answer) => ({
    header: text(answer.header) ?? '',
    ...(text(answer.choice) ? { choice: text(answer.choice) } : {}),
    ...(Array.isArray(answer.choices)
      ? {
          choices: answer.choices.filter(
            (choice): choice is string => typeof choice === 'string',
          ),
        }
      : {}),
    ...(text(answer.other) ? { other: text(answer.other) } : {}),
    ...(answer.skipped === true ? { skipped: true } : {}),
  }))
}

/** One row of the ask store, or `null` for one this console cannot answer. */
export function parseAskEntry(value: unknown): AskEntry | null {
  const raw = record(value)
  if (!raw) return null
  const sessionId = text(raw.session_id)
  const questionId = text(raw.question_id)
  const questions = readQuestions(raw.questions)
  if (!sessionId || !questionId || !questions) return null
  if (typeof raw.state !== 'string' || !STATES.has(raw.state)) return null
  const by = record(raw.by)
  const relay = record(raw.relay)
  const withdraw = record(raw.withdraw)
  const answers = readAnswers(raw.answers)
  const permission = readPermission(raw.permission, questions)
  const trust = readTrust(raw.trust)
  const terminal = readTerminal(raw.terminal)
  const heldMessage = readHeldMessage(raw.held_message, questions)
  const about = readAbout(raw.about)
  return {
    sessionId,
    questionId,
    questions,
    state: raw.state as AskState,
    ...(text(raw.turn_id) ? { turnId: text(raw.turn_id) } : {}),
    ...(about ? { about } : {}),
    ...(typeof raw.asked_at === 'number' ? { askedAt: raw.asked_at } : {}),
    ...(answers ? { answers } : {}),
    ...(by && text(by.channel)
      ? {
          by: {
            channel: text(by.channel) ?? '',
            ...(text(by.user) ? { user: text(by.user) } : {}),
          },
        }
      : {}),
    ...(text(raw.outcome) ? { outcome: text(raw.outcome) } : {}),
    ...(relay && text(relay.state)
      ? {
          relay: {
            state: text(relay.state) ?? '',
            ...(text(relay.detail) ? { detail: text(relay.detail) } : {}),
          },
        }
      : {}),
    ...(withdraw && text(withdraw.reason)
      ? {
          withdraw: {
            reason: text(withdraw.reason) ?? '',
            ...(text(withdraw.detail) ? { detail: text(withdraw.detail) } : {}),
          },
        }
      : {}),
    ...(permission ? { permission } : {}),
    ...(trust ? { trust } : {}),
    ...(terminal ? { terminal } : {}),
    ...(heldMessage ? { heldMessage } : {}),
  }
}

type Client = Pick<Awaited<ReturnType<typeof getIiiClient>>, 'call'>

/** Every row of `harness::ask::list` for one session, as the engine sent it. */
export async function readAskRows(
  client: Client,
  sessionId: string,
): Promise<Json[]> {
  const rows: Json[] = []
  let cursor: string | undefined
  do {
    const reply = await client.call<{
      entries?: unknown
      cursor?: unknown
    } | null>('harness::ask::list', {
      session_id: sessionId,
      limit: 200,
      ...(cursor ? { cursor } : {}),
    })
    if (!reply || !Array.isArray(reply.entries)) {
      throw new Error('Could not read the session’s questions.')
    }
    rows.push(
      ...records(reply.entries).filter((row) => row.session_id === sessionId),
    )
    cursor =
      typeof reply.cursor === 'string' && reply.cursor
        ? reply.cursor
        : undefined
  } while (cursor)
  return rows
}

export async function listAskEntries(sessionId: string): Promise<AskEntry[]> {
  const rows = await readAskRows(await getIiiClient(), sessionId)
  return rows.flatMap((row) => {
    const entry = parseAskEntry(row)
    return entry ? [entry] : []
  })
}

/** What the person answers a card with: one answer per question, or the word
 *  that the agent should decide by itself. */
export type AskReply =
  | { answers: readonly AskAnswer[] }
  | { letAgentDecide: true }

/** `harness::ask::answer`: resolves with the card as the harness has it now. */
export async function answerAskEntry(
  sessionId: string,
  questionId: string,
  reply: AskReply,
): Promise<AskEntry | null> {
  const client = await getIiiClient()
  const answered = await client.call<unknown>('harness::ask::answer', {
    session_id: sessionId,
    question_id: questionId,
    ...('answers' in reply ? { answers: reply.answers } : { dismissed: true }),
    by: { channel: 'chat' },
  })
  return parseAskEntry(answered)
}

/** Hands an answer that did not reach Claude Code to it again. */
export async function retryAskRelay(
  sessionId: string,
  questionId: string,
): Promise<'applied' | 'failed'> {
  const client = await getIiiClient()
  const reply = await client.call<{ state?: unknown } | null>(
    'claude-code::permissions::retry-relay',
    { session_id: sessionId, question_id: questionId },
  )
  return reply?.state === 'applied' ? 'applied' : 'failed'
}
