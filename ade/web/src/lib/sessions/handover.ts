/**
 * A chat's move from one harness to another, as `harness::switch` keeps it in
 * the transcript: one entry per move, updated in place while the new agent
 * reads the earlier messages. `harness_switch` says the chat moved,
 * `harness_switch_failed` that it did not.
 *
 * An entry without a state this console knows (an older harness's, an
 * unfinished one in a copied chat, a newer harness's) says only that the chat
 * moved: it has no `Handover`.
 */
import { getIiiClient } from '@/lib/iii-client'

export const HARNESS_SWITCH_CUSTOM_TYPE = 'harness_switch'
export const HARNESS_SWITCH_FAILED_CUSTOM_TYPE = 'harness_switch_failed'
export const HANDOFF_RENDER_FN = 'harness::handoff::render'

export type HandoverState = 'handing_over' | 'done' | 'failed'

/** What was chosen for the chat and stays with the old agent. */
export type LeftBehind = 'profile' | 'instructions' | 'skills' | 'hooks'

export interface HandoverAgent {
  /** Its name at the time; absent, the catalogue's stands in. */
  name?: string
  /** The model's name; without one, `modelId` is all there is. */
  model?: string
  modelId?: string
  /** Only when the harness has more than one account. */
  account?: string
  profile?: string
}

export interface Handover {
  state: HandoverState
  /** False: the move failed before the chat went anywhere. */
  moved: boolean
  /** The harness that has the chat; absent when nobody could tell. */
  now?: string
  oldAgent: HandoverAgent
  newAgent: HandoverAgent
  /** Why it failed, one line. */
  reason?: string
  /** What the new agent got of the chat so far. */
  earlier?: EarlierCount & {
    /** Names the text; absent, there is none to show. */
    beforeEntryId?: string
  }
  leftBehind: LeftBehind[]
  /** Settings from a previous stay in iii that no longer apply. */
  notBroughtBack?: { kinds: LeftBehind[]; profile?: string }
  permissions?: string
  approvalsEnded: boolean
}

export interface HarnessSwitchEntry {
  from: string
  to: string
  handover?: Handover
}

const STATES: ReadonlySet<string> = new Set(['handing_over', 'done', 'failed'])
const LEFT_BEHIND: ReadonlySet<string> = new Set([
  'profile',
  'instructions',
  'skills',
  'hooks',
])

type Fields = Record<string, unknown>

function fields(value: unknown): Fields {
  return value && typeof value === 'object' ? (value as Fields) : {}
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

function count(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) && value > 0
    ? Math.floor(value)
    : 0
}

function agentOf(value: unknown): HandoverAgent {
  const agent = fields(value)
  const model = fields(agent.model)
  return {
    name: text(agent.name),
    model: text(model.name),
    modelId: text(model.id),
    account: text(agent.account),
    profile: text(agent.profile),
  }
}

function knownKinds(value: unknown): LeftBehind[] {
  return Array.isArray(value)
    ? value.filter((kind): kind is LeftBehind => LEFT_BEHIND.has(kind))
    : []
}

export interface EarlierCount {
  messages: number
  calls: number
  leftOut: number
}

function counts(earlier: Fields): EarlierCount {
  return {
    messages: count(earlier.messages),
    calls: count(earlier.calls),
    leftOut: count(earlier.left_out),
  }
}

export function earlierCount(value: unknown): EarlierCount | undefined {
  const earlier = fields(value)
  return typeof earlier.messages === 'number' ? counts(earlier) : undefined
}

function earlierOf(value: unknown): Handover['earlier'] {
  if (!value || typeof value !== 'object') return undefined
  const earlier = fields(value)
  return {
    ...counts(earlier),
    beforeEntryId: text(earlier.before_entry_id),
  }
}

/** The plain sentence the harness wrote about the move. */
export function handoverSentence(data: unknown): string | undefined {
  return text(fields(data).message)
}

/** The move an entry tells about; null when it doesn't name both sides. */
export function parseHarnessSwitch(
  customType: string,
  data: unknown,
): HarnessSwitchEntry | null {
  const details = fields(data)
  const from = text(details.from)
  const to = text(details.to)
  if (!from || !to) return null
  const back = fields(details.not_brought_back)
  const kinds = knownKinds(back.kinds).filter((kind) => kind !== 'hooks')
  const moved = customType !== HARNESS_SWITCH_FAILED_CUSTOM_TYPE
  // A move that did not happen has failed, whatever else its entry says.
  const state = moved ? text(details.state) : 'failed'
  if (!state || !STATES.has(state)) return { from, to }
  return {
    from,
    to,
    handover: {
      state: state as HandoverState,
      moved,
      now: text(details.now),
      oldAgent: agentOf(details.old_agent),
      newAgent: agentOf(details.new_agent),
      reason: text(details.reason),
      earlier: earlierOf(details.earlier),
      leftBehind: knownKinds(details.left_behind),
      notBroughtBack:
        moved && kinds.length
          ? { kinds, profile: text(back.profile) }
          : undefined,
      permissions: text(details.permissions),
      approvalsEnded: details.approvals_ended === true,
    },
  }
}

export interface EarlierPart {
  text: string
  /** How much of the chat is in it; absent from a harness that doesn't say. */
  cut?: EarlierCount
}

/**
 * The earlier part as text, rendered again now: another size limit since the
 * move gives another cut. Without an entry it is the whole chat, as a handover
 * would take it along now. Null when nothing comes before the entry.
 */
export async function readEarlierPart(
  sessionId: string,
  beforeEntryId?: string,
): Promise<EarlierPart | null> {
  const client = await getIiiClient()
  const answer = fields(
    await client.call(HANDOFF_RENDER_FN, {
      session_id: sessionId,
      ...(beforeEntryId ? { before_entry_id: beforeEntryId } : {}),
    }),
  )
  if (typeof answer.text !== 'string' || !answer.text) return null
  return {
    text: answer.text,
    cut: earlierCount({ ...answer, left_out: fields(answer.omitted).count }),
  }
}
