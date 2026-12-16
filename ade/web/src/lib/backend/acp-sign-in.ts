/**
 * acp-client's sign-in to an ACP agent and sign-out from it: the agent rows,
 * and one sign-in's state, read again and again with `status`. What the agent
 * wrote (link, message, code) comes under `secret`, which traces mask.
 */
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'

export type AcpSignInPhase =
  | 'starting'
  | 'choose'
  | 'waiting'
  | 'checking'
  | 'done'
  | 'failed'
  | 'cancelled'

export interface AcpSignInMethod {
  id: string
  name: string
  description: string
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
}

export interface AcpAgentRow {
  agent: string
  harness: string
  name: string
  state: string
  /** False when the worker leaves them out (an older acp-client). */
  canSignIn: boolean
  canSignOut: boolean
}

/**
 * `status` waits up to 25 s for something newer; room to spare. The other
 * sign-in calls answer sooner, and a lost answer must not hold the window
 * for the default 5 minutes.
 */
export const ACP_STATUS_TIMEOUT_MS = 35_000

const PHASES: ReadonlySet<string> = new Set<AcpSignInPhase>([
  'starting',
  'choose',
  'waiting',
  'checking',
  'done',
  'failed',
  'cancelled',
])

const UNREADABLE = 'The agent answered with a sign-in the ADE cannot read.'

function record(raw: unknown): Record<string, unknown> {
  return raw && typeof raw === 'object' && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : {}
}

function str(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null
}

function webLink(value: unknown): URL | null {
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
  }
}

function parseRow(raw: unknown): AcpAgentRow {
  const r = record(raw)
  return {
    agent: str(r.agent) ?? '',
    harness: str(r.harness) ?? '',
    name: str(r.name) ?? '',
    state: str(r.state) ?? '',
    canSignIn: r.can_sign_in === true,
    canSignOut: r.can_sign_out === true,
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

/** The sign-in that runs for `agent`, or a new one. */
export async function startAcpSignIn(agent: string): Promise<AcpSignInState> {
  return parseState(await signInCall('acp-client::sign_in::start', { agent }))
}

export async function chooseAcpSignIn(
  id: string,
  method: string,
): Promise<AcpSignInState> {
  return parseState(
    await signInCall('acp-client::sign_in::choose', { id, method }),
  )
}

/** Answers when the state is newer than `version`, or after 25 s. */
export async function acpSignInStatus(
  id: string,
  version: number,
): Promise<AcpSignInState> {
  return parseState(
    await signInCall('acp-client::sign_in::status', { id, version }),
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

/** A call named a sign-in that is gone (ended more than 60 s ago, or a worker restart). */
export function acpSignInIsOver(error: unknown): boolean {
  return errText(error).includes('This sign-in is over.')
}
