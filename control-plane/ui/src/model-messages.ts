/**
 * The rules of received messages (design/mensagens.md, ARCHITECTURE-empresa 4.2 and A24 to A30), free of React:
 * which rows Needs you shows, the fold after three, Q13, the Messages view's groups, the count sentence,
 * the answer box's state machine, the refusal sentences and the line that says how a reply goes out.
 * Every field the control plane may not send yet is read as absent.
 */

import { askingOf, channelState, channelWord, CLOSED_BY_DISCONNECT, ticketKey } from './company'
import { monthDay } from './dates'
import { type DotTone, minutesWord, nameIn, type RowKind, rowKindIn, statusOf } from './model-work'
import { LEFT } from './questions'
import type { ActivitySummary, AttentionItem, ChannelRow, MessageChange, MessageContext, MessageProject, RefusalCode, SendsAs, ThreadAnswer, ThreadMessage } from './types'

/**
 * Q13 (a), the recommended answer: a message no clue links to a project is not in Needs you. It sits in the folded
 * "Other messages" list, out of the counts. `true` is option (b): every message is in Needs you, the unlinked ones
 * under "Which project?". It mirrors `messages::UNLINKED_NEEDS_YOU` on the machine: change both together.
 */
export const UNLINKED_NEEDS_YOU = false

/**
 * Q12 (a), the recommended answer: what the agent answers goes out with a line saying the agent wrote it.
 * Mirrors `messages::SIGN_AGENT_REPLIES` on the machine.
 */
export const SIGN_AGENT_REPLIES = true


export const CHANNELS_WITH_MESSAGES = ['slack', 'email', 'whatsapp', 'telegram'] as const
export type MessageChannelId = (typeof CHANNELS_WITH_MESSAGES)[number]

export function isMessageChannel(value: string | null | undefined): value is MessageChannelId {
  return value != null && (CHANNELS_WITH_MESSAGES as readonly string[]).includes(value)
}

// --- the item and its thread -------------------------------------------------------------

export function isMessageItem(item: Pick<AttentionItem, 'kind'>): boolean {
  return item.kind === 'message'
}

const ITEM_ID = /^control-plane:message:(.+):(\d+)$/

/** The thread of an item: its id carries it (4.2.3), else the activity it belongs to. */
export function threadIdOf(item: Pick<AttentionItem, 'id' | 'activity_id'>): string | null {
  return ITEM_ID.exec(item.id)?.[1] ?? item.activity_id
}

/**
 * The thread a row of the tree opens: a message thread's activity is its thread, and it opens the message screen,
 * not the activity detail. `null` for any other row.
 */
export function messageThreadOf(id: string | null, rows: readonly Pick<ActivitySummary, 'id' | 'kind'>[]): string | null {
  return rows.find((r) => r.id === id)?.kind === 'message.thread' ? id : null
}

export function toMs(at: number | string | null | undefined): number | null {
  if (at == null) return null
  if (typeof at === 'number') return at
  const parsed = Date.parse(at)
  return Number.isNaN(parsed) ? null : parsed
}

/** The messages after the last answer, which are the ones that wait. */
export function waitingMessages(messages: readonly ThreadMessage[]): ThreadMessage[] {
  let from = messages.length
  while (from > 0 && messages[from - 1]?.role === 'contact') from -= 1
  return messages.slice(from)
}

// --- the result (7) ---------------------------------------------------------------------------

/** The channel of a message's thread, from its activity's id (`…:message.thread:slack:<hash>`), when the thread is no longer listed. */
function channelOfThread(activityId: string | null): string | null {
  return activityId?.match(/:message\.thread:([^:]+):[^:]+$/)?.[1] ?? null
}

/** What nobody answered. An orphan leaves only when it ends. */
function settledAlone(item: Pick<AttentionItem, 'kind' | 'resolved_by'>): string {
  const reason = item.resolved_by?.reason
  if (reason === 'activity_ended' || item.kind === 'orphan') return 'It ended'
  if (reason === 'live_again') return 'It came back'
  if (reason === CLOSED_BY_DISCONNECT) return 'Closed when you disconnected the channel'
  return 'Closed on its own'
}

const RESULT_VERB: Record<string, [resolved: string, dismissed: string]> = {
  approval: ['Approved', 'Denied'],
  question: ['Answered', 'Dismissed'],
  action_required: ['Answered', 'Dismissed'],
  message: ['Answered', 'Dismissed'],
}

// `cloud_user` is the person through iii cloud.
const RESULT_WHO: Record<string, string> = { user: 'you', cloud_user: 'you', agent: 'an agent', policy: 'a policy', cloud: 'iii cloud' }

/** What Recently resolved says beside an item: how it was settled, by whom and where, as iii cloud says it (D-201). */
export function resultText(item: Pick<AttentionItem, 'kind' | 'state' | 'activity_id' | 'resolved_by'> & { id?: string; title?: string | null }, activities: readonly Pick<ActivitySummary, 'id' | 'started_from'>[]): string {
  const by = item.resolved_by
  const type = by?.actor?.type ?? by?.type
  if (!by || !type || type === 'system') return settledAlone(item)
  const message = isMessageItem(item)
  const dismissed = item.state === 'dismissed'
  if (message && dismissed) return 'Dismissed'
  const verb = by.left ? LEFT : (askingOf(item) ? ['Accepted', 'Refused'] : (RESULT_VERB[item.kind] ?? ['Closed', 'Dismissed']))[dismissed ? 1 : 0]
  if (by.origin === 'channel') {
    const channel = by.actor?.id ?? (message ? (activities.find((a) => a.id === item.activity_id)?.started_from ?? channelOfThread(item.activity_id)) : null)
    const place = isMessageChannel(channel) ? channelWord(channel) : 'the channel'
    // Anybody there can answer what an agent asks, so it says who did. In a conversation it was the person.
    return !message && by.account ? `${by.account} ${by.left ? 'left it to the agent' : `${verb.toLowerCase()} it`} from ${place}` : `${verb} ${message ? 'in' : 'from'} ${place}`
  }
  const who = message && type === 'agent' ? 'the agent, as you' : (RESULT_WHO[type] ?? 'someone')
  // Where the person was when they answered, never the channel of the conversation.
  return by.origin === 'cloud' && type !== 'cloud' ? `${verb} by ${who} · iii cloud` : `${verb} by ${who}`
}

// --- the row ----------------------------------------------------------------------------------

export interface MessageRowModel {
  itemId: string
  threadId: string | null
  who: string
  channel: MessageChannelId | null
  /** "#channel", "Direct message", "Email", "WhatsApp", "Telegram". */
  where: string
  firstLine: string
  project: { id: string; name: string } | null
  at: number | null
  /** How many of this thread wait for an answer. */
  count: number
  risk: RiskWords | null
}

/** Where it was said (1.2): a Slack channel by name, a direct message, or the channel's own word. */
export function whereWords(channel: string | null, where: ThreadAnswer['where'] | undefined): string {
  if (channel === 'slack') {
    if (where?.kind === 'dm' || !where?.label) return where?.kind === 'channel' || where?.kind === 'group' ? 'a channel' : 'Direct message'
    return where.label.startsWith('#') ? where.label : `#${where.label}`
  }
  if (channel) return channelWord(channel)
  return 'Message'
}

/** "Bob · Slack DM" → "Bob": what an item says when its thread was not read. */
function whoFromTitle(title: string | null): string | null {
  const head = title?.split(' · ')[0]?.trim()
  return head || null
}

export function messageRow(item: AttentionItem, activity: ActivitySummary | null, thread: ThreadAnswer | null, projectName: (id: string | null) => string | null): MessageRowModel {
  const fromActivity = activity?.started_from
  const fromThread = thread?.channel
  const channel = isMessageChannel(fromThread) ? fromThread : isMessageChannel(fromActivity) ? fromActivity : null
  const waiting = thread ? waitingMessages(thread.messages) : []
  const last = waiting[waiting.length - 1]
  // An email shows its subject; the others quote the newest message that waits.
  const subject = channel === 'email' ? thread?.where?.label : null
  const projectId = item.project_id ?? thread?.project?.id ?? null
  const name = projectId ? (projectName(projectId) ?? thread?.project?.name ?? projectId) : null
  return {
    itemId: item.id,
    threadId: thread?.thread_id ?? threadIdOf(item),
    who: thread?.from?.label ?? whoFromTitle(item.title) ?? 'Someone',
    channel,
    where: whereWords(channel, thread?.where),
    firstLine: subject || last?.text || item.description || item.title || '',
    project: projectId && name ? { id: projectId, name } : null,
    at: item.created_at,
    count: Math.max(1, waiting.length),
    risk: riskWords(item.risk),
  }
}

/** Needs you's rows and the folded list: with Q13 (a) a message with no project is not in Needs you. */
export function splitMessages(rows: readonly MessageRowModel[]): { needs: MessageRowModel[]; other: MessageRowModel[] } {
  if (UNLINKED_NEEDS_YOU) return { needs: [...rows], other: [] }
  return { needs: rows.filter((r) => r.project != null), other: rows.filter((r) => r.project == null) }
}

const newestFirst = (a: MessageRowModel, b: MessageRowModel) => (b.at ?? 0) - (a.at ?? 0)

const personKey = (r: MessageRowModel) => `${r.channel ?? ''}:${r.who}`

export interface PersonRow extends MessageRowModel {
  /** Every item of this person, newest first (the row shows the newest). */
  all: MessageRowModel[]
}

/** One row per person: their newest message, their count after the name ("Alex · 3"). */
export function perPerson(rows: readonly MessageRowModel[]): PersonRow[] {
  const by = new Map<string, MessageRowModel[]>()
  for (const r of [...rows].sort(newestFirst)) by.set(personKey(r), [...(by.get(personKey(r)) ?? []), r])
  return [...by.values()].map((all) => ({ ...(all[0] as MessageRowModel), count: all.reduce((n, r) => n + r.count, 0), all })).sort(newestFirst)
}

// --- the Messages view ----------------------------------------------------------------------------

export type GroupBy = 'person' | 'project' | 'channel'

export const GROUP_BY: { value: GroupBy; label: string }[] = [
  { value: 'person', label: 'Person' },
  { value: 'project', label: 'Project' },
  { value: 'channel', label: 'Channel' },
]

export interface MessageGroup {
  key: string
  title: string
  /** "n messages · Slack · Project X". */
  sub: string
  channel: MessageChannelId | null
  /** The group of messages with no project: "pick a project for each". */
  noProject: boolean
  rows: MessageRowModel[]
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`

export function groupMessages(rows: readonly MessageRowModel[], by: GroupBy): MessageGroup[] {
  const sorted = [...rows].sort(newestFirst)
  const buckets = new Map<string, MessageRowModel[]>()
  const keyOf = (r: MessageRowModel) => (by === 'person' ? personKey(r) : by === 'project' ? (r.project?.id ?? '') : (r.channel ?? ''))
  for (const r of sorted) buckets.set(keyOf(r), [...(buckets.get(keyOf(r)) ?? []), r])
  const groups: MessageGroup[] = [...buckets.entries()].map(([key, list]) => {
    const first = list[0] as MessageRowModel
    const messages = list.reduce((n, r) => n + r.count, 0)
    const people = new Set(list.map(personKey)).size
    if (by === 'person') {
      const channels = [...new Set(list.map((r) => (r.channel ? channelWord(r.channel) : null)).filter(Boolean))]
      const projects = [...new Set(list.map((r) => r.project?.name).filter(Boolean))]
      return { key, title: first.who, sub: [plural(messages, 'message', 'messages'), ...channels, ...projects].join(' · '), channel: first.channel, noProject: false, rows: list }
    }
    if (by === 'project') {
      const none = first.project == null
      return {
        key: `project:${key}`,
        title: none ? 'No project yet' : (first.project?.name ?? ''),
        sub: none ? 'pick a project for each' : `${plural(messages, 'message', 'messages')} from ${plural(people, 'person', 'people')}`,
        channel: null,
        noProject: none,
        rows: list,
      }
    }
    return { key: `channel:${key}`, title: first.channel ? channelWord(first.channel) : 'Other', sub: `${plural(messages, 'message', 'messages')} · ${plural(people, 'person', 'people')}`, channel: first.channel, noProject: false, rows: list }
  })
  // The group of the newest message first; "No project yet" last.
  return groups.sort((a, b) => Number(a.noProject) - Number(b.noProject) || newestFirst(a.rows[0] as MessageRowModel, b.rows[0] as MessageRowModel))
}

// --- the thread's look ----------------------------------------------------------------------------------

export interface Bubble {
  id: string
  who: string
  /** Mine: you or the agent as you. */
  mine: boolean
  agent: boolean
  text: string
  at: number | null
  /** One of the messages that wait for an answer. */
  waiting: boolean
  /** Before the ones that wait: shown faded. */
  earlier: boolean
  /** "Sent in Slack itself", for an answer given from the channel. */
  elsewhere: boolean
}

// --- a long conversation, read from its end -------------------------------------------------------------------------

/** The part of a conversation on screen, oldest first, and where to go on reading up. */
export type Shown = Pick<ThreadAnswer, 'messages' | 'earlier'>

/** What was read above stays there when the newest are read again. With a hole between the two, only the newest stay: a hole is never shown. */
export function withNewest(shown: Shown | null, { messages, earlier }: Shown): Shown {
  const at = shown && messages[0] ? shown.messages.findIndex((m) => m.id === messages[0]?.id) : -1
  return shown && at > 0 ? { messages: [...shown.messages.slice(0, at), ...messages], earlier: shown.earlier } : { messages, earlier }
}

/** A page of earlier messages above what is on screen. */
export function withEarlier(shown: Shown, { messages, earlier }: Shown): Shown {
  const have = new Set(shown.messages.map((m) => m.id))
  return { messages: [...messages.filter((m) => !have.has(m.id)), ...shown.messages], earlier }
}

/** "Today", "Yesterday", "Dec 12". */
function dayWord(at: number, now: number): string {
  const day = (ms: number) => new Date(ms).setHours(0, 0, 0, 0)
  const days = Math.round((day(now) - day(at)) / 86_400_000)
  if (days <= 0) return 'Today'
  if (days === 1) return 'Yesterday'
  const far = new Date(at).getFullYear() !== new Date(now).getFullYear()
  return monthDay(at, far)
}

/** The day, by the id of the first message of each. A message without a moment is of the day above it. */
export function dayHeads(list: readonly { id: string; at: number | null }[], now: number): ReadonlyMap<string, string> {
  const heads = new Map<string, string>()
  let above: string | null = null
  for (const { id, at } of list) {
    const day: string | null = at == null ? above : dayWord(at, now)
    if (day && day !== above) heads.set(id, day)
    above = day
  }
  return heads
}

export function bubbles(messages: readonly ThreadMessage[], openItem: boolean): Bubble[] {
  const waits = openItem ? new Set(waitingMessages(messages).map((m) => m.id)) : new Set<string>()
  const firstWaiting = messages.findIndex((m) => waits.has(m.id))
  return messages.map((m, i) => ({
    id: m.id,
    who: m.role === 'contact' ? (m.from?.label ?? 'Someone') : m.role === 'agent' ? 'Agent, as you' : 'You',
    mine: m.role !== 'contact',
    agent: m.role === 'agent',
    text: m.text,
    at: toMs(m.at),
    waiting: waits.has(m.id),
    earlier: firstWaiting >= 0 ? i < firstWaiting : true,
    elsewhere: m.role === 'person' && m.by === 'channel',
  }))
}

/** The pill under the last answer: who answered and that it left Needs you. */
export function answerEvent(messages: readonly ThreadMessage[], channel: string | null, openItem: boolean): string | null {
  if (openItem) return null
  const last = [...messages].reverse().find((m) => m.role !== 'contact')
  if (!last) return null
  const where = channel ? channelWord(channel) : 'the channel'
  if (last.role === 'agent') return `Answered by the agent, as you · ${where}`
  if (last.by === 'channel') return `Answered in ${where} · out of Needs you`
  return `Answered by you · ${where} · out of Needs you`
}

/** The foot of one of your messages. */
export function sentFoot(b: Pick<Bubble, 'agent' | 'elsewhere'>, channel: string | null): string {
  const where = channel ? channelWord(channel) : 'the channel'
  if (b.elsewhere) return `Sent in ${where} itself`
  return b.agent ? `Sent · ${where} · as you` : `Sent · ${where}`
}

// --- sends as (3.2) ---------------------------------------------------------------------------------------

export interface SendsAsLine {
  /** The text in order; `strong` parts are names in `fg` 500. */
  parts: { text: string; strong?: boolean }[]
  /** The app or the bot instead of you: outlined in warn. */
  warn: boolean
  /** The way to fix it: Slack without your user. */
  action: 'link_slack' | null
}

/** The line above the box. It says what `reply_as` says and never changes silently. */
export function sendsAsLine(channel: string | null, replyAs: SendsAs | null | undefined, where: string, to: string): SendsAsLine {
  const word = channel ? channelWord(channel) : 'the channel'
  const line = (parts: SendsAsLine['parts'], warn = false, action: SendsAsLine['action'] = null): SendsAsLine => ({ parts, warn, action })
  if (replyAs == null) return line([{ text: `Replies go out through ${word}` }])
  if (replyAs === 'bot') {
    if (channel === 'telegram') return line([{ text: 'Replies through ' }, { text: "iii's bot", strong: true }, { text: ' to ' }, { text: to, strong: true }, { text: ` · ${word}` }])
    return line([{ text: 'Replies go out as the iii bot. Add a user token to reply as you.' }], true, channel === 'slack' ? 'link_slack' : null)
  }
  if (replyAs === 'number') return line([{ text: 'Replies from ' }, { text: 'the business number', strong: true }, { text: ' to ' }, { text: to, strong: true }, { text: ` · ${word}` }])
  switch (channel) {
    case 'slack':
      return line([{ text: 'Replies as ' }, { text: 'you', strong: true }, { text: ' in ' }, { text: where, strong: true }, { text: ` · ${word}` }])
    case 'email':
      return line([{ text: 'Replies from ' }, { text: 'your address', strong: true }, { text: ' to ' }, { text: to, strong: true }, { text: ` · ${word}` }])
    case 'whatsapp':
      return line([{ text: 'Replies from ' }, { text: 'your phone', strong: true }, { text: ' to ' }, { text: to, strong: true }, { text: ` · ${word}` }])
    default:
      return line([{ text: 'Replies as ' }, { text: 'you', strong: true }, { text: ` · ${word}` }])
  }
}

/** The text of a line, for the screen reader and the tests. */
export function lineText(line: SendsAsLine): string {
  return line.parts.map((p) => p.text).join('')
}

// --- the answer box (3.1) --------------------------------------------------------------------------------------

export type BoxState = 'ready' | 'writing' | 'drafting' | 'draft_ready' | 'agent_answering' | 'answered_by_agent' | 'disconnected'

export interface BoxInput {
  /** The channel's worker is disconnected: nothing can go out. */
  channelDown: boolean
  /** The agent's own answer: running, or sent. */
  agent: 'idle' | 'answering' | 'answered'
  /** `draft_state` of the thread. */
  draftState: string | null | undefined
  /** The person pressed Stop drafting: the draft that lands is ignored. */
  stopped: boolean
  /** The text in the box. */
  text: string
  /** The text in the box started as the agent's draft. */
  fromDraft: boolean
}

export function boxState(i: BoxInput): BoxState {
  if (i.agent === 'answering') return 'agent_answering'
  if (i.agent === 'answered') return 'answered_by_agent'
  if (i.draftState === 'preparing' && !i.stopped) return 'drafting'
  if (i.channelDown) return 'disconnected'
  if (i.fromDraft && i.text.trim() !== '') return 'draft_ready'
  return i.text.trim() !== '' ? 'writing' : 'ready'
}

export function canSend(state: BoxState, text: string, sending: boolean): boolean {
  return (state === 'writing' || state === 'draft_ready') && text.trim() !== '' && !sending
}

/** True once the thread's last word is ours: the item closed, so the box asks for a follow-up. */
export function isAnswered(messages: readonly { role: string }[]): boolean {
  const last = messages[messages.length - 1]
  return last != null && last.role !== 'contact'
}

export function placeholder(hasAnswered: boolean): string {
  return hasAnswered ? 'Write a follow-up…' : 'Write your answer…'
}

/** What the agent bar says while it answers, and after (3.1). */
export function agentBar(state: 'agent_answering' | 'answered_by_agent', who: string, channel: string | null): { headline: string; detail: string } {
  const where = channel ? channelWord(channel) : 'the channel'
  if (state === 'agent_answering') return { headline: `The agent is answering ${who}, as you`, detail: `It reads the project, writes and sends in ${where}` }
  return {
    headline: 'Answered',
    detail: SIGN_AGENT_REPLIES ? `${who} sees it as your message, with a line saying your agent wrote it` : `${who} sees it as your message in the thread`,
  }
}

/** The "Let the agent answer" line in the row's ⋯ menu. */
export const AGENT_ANSWER_NOTE = SIGN_AGENT_REPLIES ? 'It writes and sends for you, now, signed as your agent' : 'It writes and sends as you, now'

// --- refusals (6) -----------------------------------------------------------------------------------------------

const CODES: readonly string[] = ['window_closed', 'no_user_token', 'not_allowed', 'channel_failed']

/** The refusal code of an answer of `respond` or `messages::send`: `refused.reason`, `reason` or `code`. */
export function refusalCode(answer: unknown): RefusalCode | null {
  const a = answer as { status?: string; reason?: string; code?: string; refused?: { reason?: string } | null } | null
  const raw = a?.refused?.reason ?? a?.reason ?? a?.code ?? null
  if (raw === 'failed') return 'channel_failed'
  if (raw && CODES.includes(raw)) return raw as RefusalCode
  return a?.refused ? 'channel_failed' : null
}

export function refusalWords(code: RefusalCode, channel: string | null): { headline: string; detail: string; fix: 'link' | 'retry' | 'open' } {
  const word = channel ? channelWord(channel) : 'The channel'
  switch (code) {
    case 'window_closed':
      return { headline: `${word}'s reply window is closed`, detail: `${word} only lets you answer within 24 hours of their message. Answer from the phone, or wait for them to write again. Your text is kept.`, fix: 'open' }
    case 'no_user_token':
      return { headline: `${word} can't send as you`, detail: `Your ${word} user isn't linked, so the answer can't go out as you. Link it in Sharing › Channels. Your text is kept.`, fix: 'link' }
    case 'not_allowed':
      return { headline: `${word} didn't allow it`, detail: `It doesn't let you write in this conversation. Answer in ${word} itself. Your text is kept.`, fix: 'open' }
    default:
      return { headline: "Didn't send", detail: `${word} refused it. Your text is kept. Try again.`, fix: 'retry' }
  }
}

// --- the context column (6) ----------------------------------------------------------------------------------------

export type ContextState = 'none' | 'loading' | 'unreadable' | 'ready'

export function contextState(thread: Pick<ThreadAnswer, 'project' | 'context'> | null): ContextState {
  if (!thread?.project) return thread ? 'none' : 'loading'
  if (thread.context == null) return 'loading'
  // iii cloud is a source of its own: the project's work can be read without it.
  return (thread.context.unread ?? []).filter((u) => u !== 'cloud').length >= 3 ? 'unreadable' : 'ready'
}

export type BriefState = 'preparing' | 'ready' | 'failed' | 'skipped' | 'none'

export function briefState(thread: Pick<ThreadAnswer, 'brief' | 'brief_state'> | null): BriefState {
  const s = thread?.brief_state
  if (s === 'ready' && thread?.brief) return 'ready'
  if (s === 'failed' || s === 'skipped' || s === 'preparing') return s
  return thread?.brief ? 'ready' : 'none'
}

// --- the risk (guide 2.6) ----------------------------------------------------------------------------------------

export interface RiskWords {
  /** "Asks for a secret · don't send", in a wide row and at the top of the thread. */
  long: string
  /** The question a phone's row has room for. */
  short: string
  /** `warn`: about the message itself. `alert`: doing what it asks does harm. */
  tone: 'warn' | 'alert'
}

const RISKS: Record<string, RiskWords> = {
  prompt_injection: { long: 'Tries to instruct your agent', short: 'Tries to instruct your agent', tone: 'warn' },
  asks_for_secrets: { long: "Asks for a secret · don't send", short: 'Asks for a secret?', tone: 'alert' },
  destructive: { long: 'Asks to delete something · check first', short: 'Asks to delete?', tone: 'alert' },
}

/** The words of a kind of risk; none for no risk and for a kind this screen does not know. */
export function riskWords(kind: string | null | undefined): RiskWords | null {
  return kind && Object.hasOwn(RISKS, kind) ? RISKS[kind] : null
}

/** `text` cut where any of `words` is found, exactly as written; the pieces that match are marked. */
export function marked(text: string, words: readonly string[] | undefined): { text: string; hit: boolean }[] {
  const parts: { text: string; hit: boolean }[] = []
  let at = 0
  while (at < text.length) {
    let from = text.length
    let to = text.length
    for (const w of words ?? []) {
      const i = w ? text.indexOf(w, at) : -1
      // The first one found; of two that start together, the longer.
      if (i >= 0 && (i < from || (i === from && i + w.length > to))) [from, to] = [i, i + w.length]
    }
    if (from > at) parts.push({ text: text.slice(at, from), hit: false })
    if (to > from) parts.push({ text: text.slice(from, to), hit: true })
    at = to
  }
  return parts
}

// --- the project now (guide 2.6) ---------------------------------------------------------------------------------

export interface NowRow {
  key: string
  /** Anything new the worker says reads as `other`. */
  kind: 'work' | 'ticket' | 'pr' | 'worktree' | 'other'
  /** What kind of work it is, for its icon. */
  work?: RowKind
  label: string
  tone: DotTone
  word: string
  /** Whether a change is live; absent when nobody knows. */
  up?: string
}

const NOW_ORDER: Partial<Record<DotTone, number>> = { alert: 0, warn: 0, accent: 1 }

/**
 * "Project X now": the work that lives, named and worded as in Work (what waits for the person first, what rests
 * last), then its tickets and what changed. The machine's list is from when the message was read: `activities` says
 * what is still there.
 */
export function nowRows(context: MessageContext, activities: readonly ActivitySummary[], now: number, up: (live: MessageChange['live']) => string | null = () => null): NowRow[] {
  const byId = new Map(activities.map((a) => [a.id, a]))
  const tickets = context.tickets ?? []
  const work = (context.running ?? []).flatMap(({ id }): NowRow[] => {
    const a = byId.get(id)
    if (!a) return []
    const kind = rowKindIn(a, byId)
    if (kind === 'ticket' && tickets.some((t) => t.key === ticketKey(a))) return []
    const { dot, word } = statusOf(a, kind, { orphan: false, heavy: null, waitsOn: null, terminalWaits: a.attention_count > 0, noAgent: false, now })
    return [{ key: `work:${id}`, kind: 'work', work: kind, label: nameIn(a, byId), tone: dot, word }]
  })
  return [
    ...work.sort((a, b) => (NOW_ORDER[a.tone] ?? 2) - (NOW_ORDER[b.tone] ?? 2)),
    ...tickets.map((k): NowRow => ({ key: `ticket:${k.key}`, kind: 'ticket', label: k.title || k.key, tone: 'ghost', word: ticketColumnWord(k.status) })),
    // Work that ended is in Work's Finished.
    ...(context.changes ?? []).filter((c) => c.kind !== 'activity').map((c): NowRow => {
      const at = toMs(c.at)
      return { key: `change:${c.kind}:${c.ref}`, kind: c.kind === 'pr' || c.kind === 'worktree' ? c.kind : 'other', label: c.label, tone: 'ok', word: at == null ? '' : `${minutesWord(at, now)} ago`, up: up(c.live) ?? undefined }
    }),
  ]
}

/** "Linked by ticket MOT-12", shown beside Change. */
export function howWords(how: MessageProject['how'] | undefined): string | null {
  if (!how) return null
  switch (how.by) {
    case 'ticket':
      return how.ref ? `Linked by ticket ${how.ref}` : 'Linked by a ticket it names'
    case 'repo':
      return how.ref ? `Linked by repository ${how.ref}` : 'Linked by a repository it names'
    case 'name':
      return "Linked by the project's name"
    case 'route':
      return 'You moved this conversation here before'
    case 'thread':
      return 'Same conversation as before'
    case 'agent':
      return "The agent's guess"
    default:
      return null
  }
}

/** Is the channel of the thread disconnected? Absent rows are not a reason to block. */
export function channelDown(rows: readonly ChannelRow[] | null, channel: string | null): boolean {
  if (!rows || !channel) return false
  const row = rows.find((r) => r.channel === channel)
  return row != null && channelState(row) === 'disconnected'
}

/** The first letter of a name, past what leads it ("@bob" is B); a phone number gives its first digit. */
export function initialOf(name: string): string {
  return (/\p{L}/u.exec(name)?.[0] ?? /\p{N}/u.exec(name)?.[0] ?? '?').toUpperCase()
}

/** The column of a ticket in words, from the kanban status the context carries. */
export function ticketColumnWord(status: string): string {
  const clean = status.replace(/[_-]+/g, ' ').trim()
  return clean ? clean.charAt(0).toUpperCase() + clean.slice(1).toLowerCase() : ''
}

/**
 * Q13 (a): a thread no project holds is not waiting. Nothing about it may count: it leaves the attention list and the
 * active rows (the "Other messages" fold keeps it, from the raw items), so no panel, tile, strip or briefing sees it. The
 * machine's number is already without it.
 */
export function settleUnlinked<T extends { active: ActivitySummary[]; attention: AttentionItem[]; }>(snap: T): T {
  if (UNLINKED_NEEDS_YOU) return snap
  const aside = (i: AttentionItem) => isMessageItem(i) && !i.project_id
  const dropped = snap.attention.filter(aside)
  if (dropped.length === 0 && !snap.active.some((a) => a.kind === 'message.thread' && !a.project_id)) return snap
  return {
    ...snap,
    active: snap.active.filter((a) => !(a.kind === 'message.thread' && !a.project_id)),
    attention: snap.attention.filter((i) => !aside(i)),
  }
}

/**
 * What `attention::respond` and `messages::send` answered for a message (A26): `completed` when it was done,
 * `accepted` when the agent took a draft or an answer and works on it (the thread says when it lands), and
 * `refused` with a `reason` code when the channel said no. Anything else is a refusal too.
 */
export function isRefusal(answer: unknown): boolean {
  const status = (answer as { status?: string } | null)?.status
  return status != null && !['completed', 'accepted', 'sent'].includes(status)
}

export function isAccepted(answer: unknown): boolean {
  return (answer as { status?: string } | null)?.status === 'accepted'
}
