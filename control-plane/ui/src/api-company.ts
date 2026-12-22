/** The calls of the company view: briefing, New work, chat, message, channels and chat keys. */

import type { ExtensionIii } from '@iii-dev/console-ui'
import type {
  ActivityResult,
  AgentProfile,
  ChannelRow,
  ChatOpenResponse,
  ChatScope,
  Command,
  OriginLink,
  Preview,
  StartedWork,
  SummaryResponse,
  SummaryWindow,
  WorkStartRequest,
  WorkStartResponse,
} from './types'

export function fetchSummary(iii: ExtensionIii, window: SummaryWindow): Promise<SummaryResponse> {
  return iii.call<SummaryResponse>('control-plane::summary::get', { window })
}

/** The person left Activity after seeing the briefing: moves "since you last looked". Absent on an older control plane. */
export function markSeen(iii: ExtensionIii): Promise<unknown> {
  return iii.call('control-plane::summary::seen', {}).catch(() => undefined)
}

export async function fetchAgents(iii: ExtensionIii): Promise<AgentProfile[]> {
  const out = await iii.call<{ agents?: AgentProfile[]; profiles?: AgentProfile[] } | AgentProfile[]>('directory::agents::list', {})
  if (Array.isArray(out)) return out
  return out.agents ?? out.profiles ?? []
}

export function startWork(iii: ExtensionIii, request: WorkStartRequest): Promise<WorkStartResponse> {
  return iii.call<WorkStartResponse>('control-plane::work::start', { ...request })
}

/** What the person started and has not opened yet, newest first. */
export async function fetchStarted(iii: ExtensionIii): Promise<StartedWork[]> {
  return (await iii.call<{ items: StartedWork[] }>('control-plane::work::started', {})).items
}

/** The person opened it, or put it away: it leaves the list. */
export function openedWork(iii: ExtensionIii, activityId: string): Promise<unknown> {
  return iii.call('control-plane::work::opened', { activity_id: activityId }).catch(() => undefined)
}

export function fetchResult(iii: ExtensionIii, activityId: string): Promise<ActivityResult> {
  return iii.call<ActivityResult>('control-plane::activities::result', { activity_id: activityId })
}

/** What the person first asked of a session, for Run again; empty when it is not there to read. */
export async function firstInstruction(iii: ExtensionIii, sessionId: string): Promise<string> {
  const page = await iii
    .call<{ messages: { message?: { content?: string | { type: string; text?: string }[] } }[] }>('session::messages', { session_id: sessionId, roles: ['user'], limit: 1 })
    .catch(() => null)
  const content = page?.messages[0]?.message?.content
  if (typeof content === 'string') return content
  return (content ?? []).flatMap((block) => (block.type === 'text' && block.text ? [block.text] : [])).join('\n\n')
}

/** "Choose a folder…": the harness makes the project from a typed path. */
export async function createProject(iii: ExtensionIii, folder: string): Promise<string> {
  const name = folder.split('/').filter(Boolean).pop() ?? folder
  const out = await iii.call<{ project: { id: string } }>('harness::projects::create', { name, color: 'blue', folders: [folder] })
  return out.project.id
}

export function openChat(iii: ExtensionIii, message: string, agent?: string): Promise<ChatOpenResponse> {
  return iii.call<ChatOpenResponse>('control-plane::chat::open', { scope: { type: 'company' }, message, ...(agent ? { agent } : {}) })
}

/** The scope of a conversation; `null` for a conversation the Activity did not open. Absent on an older control plane. */
export function chatScope(iii: ExtensionIii, sessionId: string): Promise<ChatScope | null> {
  return iii.call<ChatScope | null>('control-plane::chat::get', { session_id: sessionId }).catch(() => null)
}

export function fetchOrigin(iii: ExtensionIii, activityId: string): Promise<OriginLink | null> {
  return iii.call<OriginLink>('control-plane::activities::origin', { activity_id: activityId }).catch(() => null)
}

/** A message to a running agent goes through the gateway: preview, then execute. */
export async function sendMessage(iii: ExtensionIii, activityId: string, text: string): Promise<Command> {
  const preview = await iii.call<Preview>('control-plane::commands::preview', { action: 'message', target: { activity_id: activityId }, args: { text } })
  return iii.call<Command>('control-plane::commands::execute', { preview_id: preview.preview_id, idempotency_key: `msg-${activityId}-${Date.now()}` })
}

export async function fetchChannels(iii: ExtensionIii): Promise<ChannelRow[]> {
  const out = await iii.call<{ channels: ChannelRow[] }>('control-plane::channels::list', {})
  return out.channels ?? []
}

export function setChannel(iii: ExtensionIii, channel: string, change: { enabled?: boolean; kinds?: string[] }): Promise<{ channels: ChannelRow[] }> {
  return iii.call('control-plane::channels::set', { channel, ...change })
}

export function unpair(iii: ExtensionIii, channel: string): Promise<unknown> {
  return iii.call('control-plane::channels::unpair', { channel })
}

/** Connect: a channel whose settings say where it sends is connected now; any other waits for a message. */
export function connect(iii: ExtensionIii, channel: string): Promise<{ sends_to: ChannelRow['sends_to'] }> {
  return iii.call('control-plane::channels::connect', { channel })
}

export function sendTest(iii: ExtensionIii, channel: string): Promise<unknown> {
  return iii.call('control-plane::channels::test', { channel })
}
