/**
 * acp-client's sign-in to an ACP agent and sign-out from it: the agent rows,
 * and one sign-in's state, read again and again with `status`. What the agent
 * wrote (link, message, code, a terminal's output) comes under `secret`, and
 * what is typed goes under `secret_data`: traces mask both.
 */
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'

export type AcpSignInPhase =
  | 'starting'
  | 'choose'
  | 'waiting'
  | 'terminal'
  | 'checking'
  | 'done'
  | 'failed'
  | 'cancelled'

export interface AcpSignInMethod {
  id: string
  name: string
  description: string
}

/** What a sign-in's command printed, from position `start` of all of it. */
export interface AcpTerminalOutput {
  start: number
  bytes: Uint8Array
}

export interface AcpSignInState {
  id: string
  agent: string
  state: AcpSignInPhase
  /** Grows with each change: an answer with a lower one is older. */
  version: number
  methods: AcpSignInMethod[]
  /** The computer that runs iii cannot open a browser page. */
  noDisplay: boolean
  otherWays: boolean
  /** Only http and https; anything else reads as null. */
  url: URL | null
  message: string | null
  code: string | null
  /** The terminal's size, set by its owner. */
  cols: number | null
  rows: number | null
  /**
   * The window that owns the terminal: it sets the size and answers the
   * program's queries. Null when none was named yet.
   */
  owner: string | null
  output: AcpTerminalOutput | null
}

export interface AcpAgentRow {
  agent: string
  harness: string
  name: string
  state: string
  /** What to do about the state. */
  detail: string | null
  /** False when the worker leaves them out (an older acp-client). */
  canSignIn: boolean
  canSignOut: boolean
  /** Its sign-in is a key that iii keeps, and nothing outside iii has. */
  keptKey: boolean
  /** Why such an agent needs a sign-in, without how to do it. */
  why: string | null
  /** Only a sign-out's answer has one: what the person should know after it. */
  note: string | null
}

/**
 * `status` waits up to 25 s for something newer; room to spare. The other
 * sign-in calls answer sooner, and a lost answer must not hold the window
 * for the default 5 minutes.
 */
export const ACP_STATUS_TIMEOUT_MS = 35_000

/** `input` is answered at once; a lost answer must not hold the next keys. */
const INPUT_TIMEOUT_MS = 5_000

const PHASES: ReadonlySet<string> = new Set<AcpSignInPhase>([
  'starting',
  'choose',
  'waiting',
  'terminal',
  'checking',
  'done',
  'failed',
  'cancelled',
])

const UNREADABLE = 'The agent answered with a sign-in the ADE cannot read.'

export function record(raw: unknown): Record<string, unknown> {
  return raw && typeof raw === 'object' && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : {}
}

export function str(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null
}

export function num(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null
}

/** An http or https link, else null. */
export function webLink(value: unknown): URL | null {
  const text = str(value)
  if (!text) return null
  // Not URL.canParse: Safari has it only from 17.
  try {
    const url = new URL(text)
    return url.protocol === 'http:' || url.protocol === 'https:' ? url : null
  } catch {
    return null
  }
}

function terminalOutput(
  secret: Record<string, unknown>,
): AcpTerminalOutput | null {
  const text = typeof secret.output === 'string' ? secret.output : null
  const start = num(secret.output_start)
  if (text === null || start === null) return null
  return { start, bytes: Uint8Array.from(atob(text), (c) => c.charCodeAt(0)) }
}

function parseState(raw: unknown): AcpSignInState {
  const r = record(raw)
  const id = str(r.id)
  const state = str(r.state)
  if (
    !id ||
    !state ||
    !PHASES.has(state) ||
    typeof r.version !== 'number' ||
    !Number.isFinite(r.version)
  ) {
    throw new Error(UNREADABLE)
  }
  const secret = record(r.secret)
  return {
    id,
    agent: str(r.agent) ?? '',
    state: state as AcpSignInPhase,
    version: r.version,
    methods: (Array.isArray(r.methods) ? r.methods : []).flatMap((m) => {
      const method = record(m)
      const methodId = str(method.id)
      return methodId
        ? [
            {
              id: methodId,
              name: str(method.name) ?? methodId,
              description: str(method.description) ?? '',
            },
          ]
        : []
    }),
    noDisplay: r.no_display === true,
    otherWays: r.other_ways === true,
    url: webLink(secret.url),
    message: str(secret.message),
    code: str(secret.code),
    cols: num(r.cols),
    rows: num(r.rows),
    owner: str(r.owner),
    output: terminalOutput(secret),
  }
}

function parseRow(raw: unknown): AcpAgentRow {
  const r = record(raw)
  return {
    agent: str(r.agent) ?? '',
    harness: str(r.harness) ?? '',
    name: str(r.name) ?? '',
    state: str(r.state) ?? '',
    detail: str(r.detail),
    canSignIn: r.can_sign_in === true,
    canSignOut: r.can_sign_out === true,
    keptKey: r.kept_key === true,
    why: str(r.why),
    note: str(r.note),
  }
}

async function call(
  functionId: string,
  payload: Record<string, unknown>,
): Promise<unknown> {
  return (await getIiiClient()).call(functionId, payload)
}

async function signInCall(
  functionId: string,
  payload: Record<string, unknown>,
): Promise<unknown> {
  return (await getIiiClient()).call(functionId, payload, {
    timeoutMs: ACP_STATUS_TIMEOUT_MS,
  })
}

export async function listAcpAgents(): Promise<AcpAgentRow[]> {
  const agents = record(await call('acp-client::agents::list', {})).agents
  return Array.isArray(agents) ? agents.map(parseRow) : []
}

/** The sign-in that runs for `agent`, or a new one, its terminal owned by the window `owner`. */
export async function startAcpSignIn(
  agent: string,
  owner: string,
): Promise<AcpSignInState> {
  return parseState(
    await signInCall('acp-client::sign_in::start', { agent, owner }),
  )
}

export async function chooseAcpSignIn(
  id: string,
  method: string,
  owner: string,
): Promise<AcpSignInState> {
  return parseState(
    await signInCall('acp-client::sign_in::choose', { id, method, owner }),
  )
}

/**
 * Answers when the state is newer than `version`, or there is output after
 * `outputOffset`, or after 25 s. With no offset it carries no output.
 */
export async function acpSignInStatus(
  id: string,
  version: number,
  outputOffset: number | null = null,
): Promise<AcpSignInState> {
  return parseState(
    await signInCall('acp-client::sign_in::status', {
      id,
      version,
      ...(outputOffset === null ? {} : { output_offset: outputOffset }),
    }),
  )
}

/** Types into a sign-in's terminal, sets its size, takes it for `owner`, or all three. */
export async function sendAcpSignInInput(
  id: string,
  input: { data?: string; cols?: number; rows?: number; owner?: string },
): Promise<void> {
  const { data, ...rest } = input
  await (await getIiiClient()).call(
    'acp-client::sign_in::input',
    { id, ...(data === undefined ? {} : { secret_data: data }), ...rest },
    { timeoutMs: INPUT_TIMEOUT_MS },
  )
}

/** Answers once the sign-in has ended, so a `start` after it begins anew. */
export async function cancelAcpSignIn(id: string): Promise<AcpSignInState> {
  return parseState(await signInCall('acp-client::sign_in::cancel', { id }))
}

/** Answers the agent's row after the probe that follows the sign-out. */
export async function signOutAcpAgent(agent: string): Promise<AcpAgentRow> {
  return parseRow(await call('acp-client::sign_out', { agent }))
}

/**
 * Waits behind a probe that runs, then probes again: up to an agent start,
 * `initialize` and `session/new` each.
 */
const PROBE_TIMEOUT_MS = 150_000

/** Starts the agent once and answers its row; waits for a probe that runs. */
export async function probeAcpAgent(agent: string): Promise<AcpAgentRow> {
  return parseRow(
    await (await getIiiClient()).call(
      'acp-client::agents::probe',
      { agent },
      { timeoutMs: PROBE_TIMEOUT_MS },
    ),
  )
}

/** A call named a sign-in that is gone (ended more than 60 s ago, or a worker restart). */
export function acpSignInIsOver(error: unknown): boolean {
  return errText(error).includes('This sign-in is over.')
}
