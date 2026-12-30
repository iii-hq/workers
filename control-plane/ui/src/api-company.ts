/** The calls of the company view: briefing, New work, chat, message, channels and chat keys. */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import type {
  AttentionItem,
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

/** Why something did not happen, for the person: the sentence without its code, and never the words of the store. */
export function whyNot(cause: unknown): string {
  const code = errorCode(cause)
  if (code === 'database_error') return "This machine couldn't read or save what it keeps. Try again in a minute."
  const text = errorMessage(cause)
  return code && text.startsWith(`${code}: `) ? text.slice(code.length + 2) : text
}

/** The machine stopped these before the agent. */
const STOPPED = new Set(['provider_unavailable', 'not_open', 'not_found', 'forbidden'])
const UNDECIDED = /^Nothing was decided: /

/** An answer that surely did not reach who asked says so first. What the machine answers for itself was sent to no one. */
const notSent = (item: Pick<AttentionItem, 'source'>, sure: boolean, text: string): string =>
  sure && item.source !== 'control-plane' ? `Not sent: ${text.replace(UNDECIDED, '')}` : text

/** Why the call of an answer failed. One that may have counted, or that nobody knows of, never says that it was not sent. */
export function whyNotSent(item: Pick<AttentionItem, 'source'>, cause: unknown): string {
  const code = errorCode(cause) ?? ''
  const text = code === 'provider_unavailable' ? 'this agent is offline.' : whyNot(cause)
  return notSent(item, STOPPED.has(code) || UNDECIDED.test(text), text)
}

/** Why an answer was not taken, by who was asked. `otherwise` is for when they give no reason. */
export function whyNotTaken(item: Pick<AttentionItem, 'source'>, answer: { status: string; reason?: string; message?: string }, otherwise: string): string {
  return notSent(item, answer.status === 'refused' && answer.reason !== 'no_answer', answer.message || otherwise)
}

/** Over an answer with a problem. */
export const answerHeadline = (problem: string): string => (problem.startsWith('Not sent: ') ? "The answer didn't go through" : 'The answer may not have gone through')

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
  try {
    const out = await iii.call<{ channels: ChannelRow[] }>('control-plane::channels::list', {})
    return out.channels ?? []
  } catch (cause) {
    throw new Error(whyNot(cause))
  }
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

/** The person's answer to who asked to receive: accepting moves the channel at once, and refusing changes nothing. */
export function answerRequest(iii: ExtensionIii, requestId: string, accept: boolean): Promise<unknown> {
  return iii.call(`control-plane::channels::${accept ? 'accept' : 'refuse'}`, { request_id: requestId })
}

/** Sends the channel somewhere else, as the person writes it: its worker says which place that is. */
export function changeReceiver(iii: ExtensionIii, channel: string, to: string): Promise<{ sends_to: ChannelRow['sends_to'] }> {
  return iii.call('control-plane::channels::change', { channel, to })
}

export function sendTest(iii: ExtensionIii, channel: string): Promise<unknown> {
  return iii.call('control-plane::channels::test', { channel })
}
