/**
 * The harness's stored questions (`harness::ask::list`): read, answered and
 * closed. The store is the truth about a question of any agent, iii's own or
 * one outside it (Claude Code, an ACP agent).
 */

import type { FileBlock } from '@/lib/attachments/store'
import type { HarnessImageBlock } from './harness-send'

/** A session's questions as the harness stores them. */
export interface AskList {
  /** The plain ones, open and settled, the oldest first. */
  questions: AskEntry[]
  /** A card in the transcript waits whose answer any message would be. */
  cardTakesMessages: boolean
}

/** Read a session's plain questions, answer one and close one. */
export interface AskBackend {
  list(sessionId: string): Promise<AskList>
  answer(
    sessionId: string,
    entry: AskEntry,
    answers: readonly AskAnswer[],
  ): Promise<AskEntry>
  close(sessionId: string, entry: AskEntry): Promise<AskEntry>
}

/** The slice of the engine client these calls need. */
export interface AskClient {
  call<T = unknown>(
    functionId: string,
    payload?: Record<string, unknown>,
    options?: { timeoutMs?: number },
  ): Promise<T>
}

export interface AskOption {
  label: string
  description?: string
  recommended: boolean
  /** Markdown shown under the option. */
  preview?: string
}

export interface AskQuestion {
  header: string
  question: string
  multiSelect: boolean
  /** None on a question that is answered in words alone. */
  options: readonly AskOption[]
  /** False when only the options answer it. */
  freeText: boolean
}

/** One question's answer, as `harness::ask::answer` takes it. */
export interface AskAnswer {
  header: string
  choice?: string
  choices?: string[]
  other?: string
  /** The blocks a message carries its files in. */
  attachments?: (HarnessImageBlock | FileBlock)[]
}

export interface AskEntry {
  questionId: string
  /** The turn that asked. */
  turnId?: string
  questions: readonly AskQuestion[]
  askedAt: number
  /**
   * `waiting`: takes an answer. `settling`: one was given and is on its way
   * to the agent. `closed`: answered, dismissed or withdrawn.
   */
  phase: 'waiting' | 'settling' | 'closed'
  /** Its deadline passed; it still takes an answer. */
  expired: boolean
  outcome?: string
  answers?: readonly AskAnswer[]
  /** The worker whose agent waits for the answer inside its call. */
  deliverTo?: string
  /** What the decision is about (`scope`, `security`, …). */
  kind: string
  why?: string
  ticket?: string
  blocks: readonly string[]
  /** The agent goes on while it waits. */
  keepWorking: boolean
  /** An answer may carry files. */
  takesFiles: boolean
  /** A sub-agent's question that the agent above it looks at first. */
  waitsOnAgent: boolean
}

const LIST_FN = 'harness::ask::list'
const ANSWER_FN = 'harness::ask::answer'
const DISMISS_FN = 'harness::ask::dismiss'
const BY_CHAT = { channel: 'chat' } as const
/** A worker's agent gets 10 s to take its answer; the store some on top. */
const ANSWER_TIMEOUT_MS = 30_000
const LIST_TIMEOUT_MS = 10_000

/** Requests with more to show than a question: their card in the transcript
 *  answers them. */
const CARD_OBJECTS = ['permission', 'trust', 'terminal', 'held_message', 'form']

/** The kinds `harness::ask::answer` lets a person dismiss. */
const DISMISSIBLE_KINDS = new Set(['scope', 'routine', 'run_health'])

type Row = Record<string, unknown>

const isRow = (value: unknown): value is Row =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const textOf = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value : undefined

function parseOption(value: unknown): AskOption | null {
  const label = isRow(value) ? textOf(value.label) : undefined
  if (!isRow(value) || !label) return null
  const description = textOf(value.description)
  const preview = textOf(value.preview)
  return {
    label,
    recommended: value.recommended === true,
    ...(description ? { description } : {}),
    ...(preview ? { preview } : {}),
  }
}

function parseQuestion(value: unknown): AskQuestion | null {
  if (!isRow(value)) return null
  const header = textOf(value.header)
  const question = textOf(value.question)
  if (!header || !question || !Array.isArray(value.options)) return null
  const options = value.options.map(parseOption)
  if (!options.every((option) => option !== null)) return null
  const freeText = value.free_text !== false
  if (options.length === 0 && !freeText) return null
  return {
    header,
    question,
    multiSelect: value.multi_select === true,
    options,
    freeText,
  }
}

export function askPhase(row: Row): AskEntry['phase'] {
  switch (row.state) {
    case 'open':
    case 'expired':
      return 'waiting'
    case 'answering':
      // With no outcome it is the notice of a passed deadline on its way: the
      // question opens again as `expired`.
      return row.outcome ? 'settling' : 'waiting'
    default:
      return 'closed'
  }
}

/** Who asked, and about what: enough to answer or close any row. */
export type Asker = Pick<
  AskEntry,
  'questionId' | 'turnId' | 'deliverTo' | 'kind'
>

export function askerOf(row: Row): Asker {
  const turnId = textOf(row.turn_id)
  const deliverTo = textOf(row.deliver_to)
  const about = isRow(row.about) ? row.about : {}
  return {
    questionId: String(row.question_id),
    ...(turnId ? { turnId } : {}),
    ...(deliverTo ? { deliverTo } : {}),
    kind: textOf(about.class) ?? 'scope',
  }
}

/** A plain question, or `null` for a request with more to show and for a row
 *  that can't be read whole. */
export function parseAskEntry(row: unknown): AskEntry | null {
  if (!isRow(row) || CARD_OBJECTS.some((name) => isRow(row[name]))) return null
  const questionId = textOf(row.question_id)
  if (!questionId || !Array.isArray(row.questions)) return null
  const questions = row.questions.map(parseQuestion)
  if (questions.length === 0 || !questions.every((q) => q !== null)) return null
  const about = isRow(row.about) ? row.about : {}
  const why = textOf(about.why)
  const ticket = textOf(about.ticket)
  return {
    ...askerOf(row),
    questionId,
    questions,
    askedAt: typeof row.asked_at === 'number' ? row.asked_at : 0,
    phase: askPhase(row),
    expired: row.state === 'expired',
    ...(typeof row.outcome === 'string' ? { outcome: row.outcome } : {}),
    ...(Array.isArray(row.answers)
      ? { answers: row.answers as AskAnswer[] }
      : {}),
    ...(why ? { why } : {}),
    ...(ticket ? { ticket } : {}),
    blocks: Array.isArray(about.blocks)
      ? about.blocks.filter((block) => typeof block === 'string')
      : [],
    keepWorking: row.keep_working === true,
    takesFiles: row.takes_files === true,
    waitsOnAgent: row.waits_on === 'agent',
  }
}

/** Every stored row of one session, all pages. */
export async function listAskRows(
  client: AskClient,
  sessionId: string,
): Promise<Row[]> {
  const rows: Row[] = []
  let cursor: string | undefined
  do {
    const reply = await client.call<{
      entries?: unknown
      cursor?: unknown
    } | null>(
      LIST_FN,
      { session_id: sessionId, limit: 200, ...(cursor ? { cursor } : {}) },
      { timeoutMs: LIST_TIMEOUT_MS },
    )
    if (!reply || !Array.isArray(reply.entries)) {
      throw new Error('Could not read the session’s questions.')
    }
    for (const row of reply.entries) {
      if (isRow(row) && row.session_id === sessionId) rows.push(row)
    }
    cursor =
      typeof reply.cursor === 'string' && reply.cursor
        ? reply.cursor
        : undefined
  } while (cursor)
  return rows
}

/** Claude Code's worker takes a message for the answer to its open card, also
 *  when it asks for a permission or a folder's trust. Other agents don't. */
function isCardTakingMessages(row: Row): boolean {
  return (
    row.deliver_to === 'claude-code' &&
    (isRow(row.permission) || isRow(row.trust)) &&
    askPhase(row) === 'waiting'
  )
}

async function listAsks(
  client: AskClient,
  sessionId: string,
): Promise<AskList> {
  const rows = await listAskRows(client, sessionId)
  return {
    questions: rows
      .map(parseAskEntry)
      .filter((entry) => entry !== null)
      .sort((a, b) => a.askedAt - b.askedAt),
    cardTakesMessages: rows.some(isCardTakingMessages),
  }
}

function settledEntry(row: unknown): AskEntry {
  const entry = parseAskEntry(row)
  if (!entry) throw new Error('The harness sent no question back.')
  return entry
}

/** What names a question in a call. The harness takes an answer to a question
 *  it lost its entry of only with the turn that asked. */
const nameOf = (sessionId: string, { questionId, turnId }: Asker) => ({
  session_id: sessionId,
  question_id: questionId,
  ...(turnId ? { turn_id: turnId } : {}),
})

/** Answer a question once: the harness refuses every answer after the first. */
async function answerAsk(
  client: AskClient,
  sessionId: string,
  entry: AskEntry,
  answers: readonly AskAnswer[],
): Promise<AskEntry> {
  return settledEntry(
    await client.call(
      ANSWER_FN,
      { ...nameOf(sessionId, entry), answers, by: BY_CHAT },
      { timeoutMs: ANSWER_TIMEOUT_MS },
    ),
  )
}

/**
 * Whether a question can be dismissed. iii's own agent isn't waiting: its
 * question closes and nobody is told, whatever it was about. A worker's agent
 * waits inside its call, so it has to be told, and the harness passes a
 * dismissal on for some kinds only.
 */
export function canDismissAsk(
  entry: Pick<AskEntry, 'deliverTo' | 'kind'>,
): boolean {
  return entry.deliverTo === undefined || DISMISSIBLE_KINDS.has(entry.kind)
}

/** Close a question without an answer, telling an agent that waits for it. */
function closeAsk(
  client: AskClient,
  sessionId: string,
  asker: Asker,
): Promise<unknown> {
  const { turn_id, ...question } = nameOf(sessionId, asker)
  const [fn, payload] =
    asker.deliverTo === undefined
      ? [DISMISS_FN, question]
      : [ANSWER_FN, { ...question, turn_id, dismissed: true }]
  return client.call(
    fn,
    { ...payload, by: BY_CHAT },
    { timeoutMs: ANSWER_TIMEOUT_MS },
  )
}

/** Close whatever this id names, a permission request too. */
export async function dismissAsk(
  client: AskClient,
  sessionId: string,
  questionId: string,
): Promise<'dismissed' | 'no-entry'> {
  const rows = await listAskRows(client, sessionId)
  const row = rows.find((each) => each.question_id === questionId)
  if (!row) return 'no-entry'
  // Settled meanwhile (another tab answered): nothing left to dismiss.
  if (askPhase(row) !== 'waiting') return 'dismissed'
  const asker = askerOf(row)
  if (!canDismissAsk(asker)) {
    throw new Error('The agent waits for this one. It needs an answer.')
  }
  await closeAsk(client, sessionId, asker)
  return 'dismissed'
}

export function askBackend(client: () => Promise<AskClient>): AskBackend {
  return {
    list: async (sessionId) => listAsks(await client(), sessionId),
    answer: async (sessionId, entry, answers) =>
      answerAsk(await client(), sessionId, entry, answers),
    close: async (sessionId, entry) =>
      settledEntry(await closeAsk(await client(), sessionId, entry)),
  }
}
