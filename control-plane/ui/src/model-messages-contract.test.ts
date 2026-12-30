// What the control plane really sends for a message, copied from what control-plane/tests/messages.rs asserts
// and from control-plane/src/messages/{thread,actions,mod}.rs, parsed by the Console's rules.
import { describe, expect, it } from 'vitest'
import { waitTotal } from './company'
import { boxState, isAccepted, isAnswered, isRefusal, messageRow, refusalCode, sendsAsLine, lineText, splitMessages, threadIdOf, waitingMessages } from './model-messages'
import type { ActivitySummary, AttentionItem, ThreadAnswer } from './types'

// The id of a thread activity is `default:messages:message.thread:<channel>:<16 hex>`: it has colons itself.
const THREAD = 'default:messages:message.thread:slack:0f3a9c5d7e1b2a64'

// `thread.rs::read`, for a Slack DM that waits, linked by the agent to project p1.
const thread: ThreadAnswer = {
  thread_id: THREAD,
  channel: 'slack',
  why: 'dm',
  from: { label: 'Bob' },
  where: { kind: 'dm' },
  project: { id: 'p1', name: 'my-app', how: { by: 'agent' } },
  context: { running: [{ id: 'a1', label: 'Agent session', state: 'running' }], tickets: [], changes: [{ kind: 'activity', ref: 'a2', label: 'Release (failed)', at: 5 }], unread: ['kanban'] },
  brief: { wants: 'Is my-app down?', matters: null, reply: 'Looking at it now.', risk: null, facts: [{ kind: 'ticket', ref: 'KAN-1', label: 'Fix it' }] },
  brief_state: 'ready',
  draft: null,
  draft_state: null,
  reply_as: 'person',
  item_id: `control-plane:message:${THREAD}:1`,
  messages: [{ id: '1', role: 'contact', from: { label: 'Bob' }, text: 'my-app is down?', at: 1000 }],
  cursor: '1',
}

// `thread.rs::raise_or_touch`: the open item.
const item: AttentionItem = {
  id: `control-plane:message:${THREAD}:1`,
  activity_id: THREAD,
  project_id: 'p1',
  source: 'control-plane',
  kind: 'message',
  severity: 'info',
  title: 'Bob · Slack DM',
  description: 'my-app is down?',
  actions: [
    { id: 'reply', label: 'Reply', style: 'primary', input: { kind: 'text', options: [], multiple: false } },
    { id: 'draft', label: 'Draft a reply' },
    { id: 'agent_reply', label: 'Let the agent reply' },
    { id: 'dismiss', label: 'Dismiss' },
    { id: 'move', label: 'Move', input: { kind: 'choice', options: ['p1'], multiple: false } },
  ],
  state: 'open',
  created_at: 1000,
} as never

// `thread.rs::publish`.
const activity = { id: THREAD, kind: 'message.thread', label: 'Message', name: 'Bob · Slack DM', started_from: 'slack', project_id: 'p1', observed_state: 'waiting', reason: 'unanswered', capabilities: ['inspect', 'message'] } as unknown as ActivitySummary

describe('the control plane message contract', () => {
  it('takes the thread of an item whose thread id has colons', () => {
    expect(threadIdOf(item)).toBe(THREAD)
  })

  it('builds the row from the real item, activity and thread', () => {
    const row = messageRow(item, activity, thread, (id) => (id === 'p1' ? 'my-app' : null))
    expect(row.threadId).toBe(THREAD)
    expect(row.who).toBe('Bob')
    expect(row.channel).toBe('slack')
    expect(row.firstLine).toBe('my-app is down?')
    expect(row.project).toEqual({ id: 'p1', name: 'my-app' })
    expect(row.count).toBe(1)
  })

  it('builds the row from the item alone when the thread was not read', () => {
    const row = messageRow(item, activity, null, () => null)
    expect(row.who).toBe('Bob')
    expect(row.firstLine).toBe('my-app is down?')
  })

  it('keeps an unlinked thread out of Needs you', () => {
    const unlinked = { ...item, project_id: null } as AttentionItem
    const row = messageRow(unlinked, { ...activity, project_id: null } as ActivitySummary, { ...thread, project: null }, () => null)
    expect(splitMessages([row])).toEqual({ needs: [], other: [row] })
  })

  it('reads a thread with no item as answered and one with a waiting contact as not', () => {
    expect(isAnswered(thread.messages)).toBe(false)
    expect(isAnswered([...thread.messages, { id: '2', role: 'person', text: 'On it', at: 2, by: 'console' }])).toBe(true)
    expect(waitingMessages(thread.messages)).toHaveLength(1)
  })

  it('knows what respond answers', () => {
    // `{status: "accepted"}`: the agent took a draft or an answer; it is not a refusal.
    expect(isRefusal({ status: 'accepted' })).toBe(false)
    expect(isAccepted({ status: 'accepted' })).toBe(true)
    expect(isRefusal({ status: 'completed' })).toBe(false)
    expect(isRefusal({ status: 'sent' })).toBe(false)
    // `{status: "refused", reason: "no_user_token"}`
    expect(isRefusal({ status: 'refused', reason: 'no_user_token' })).toBe(true)
    expect(refusalCode({ status: 'refused', reason: 'no_user_token' })).toBe('no_user_token')
    expect(refusalCode({ status: 'refused', reason: 'window_closed' })).toBe('window_closed')
    expect(refusalCode({ status: 'refused', reason: 'channel_failed' })).toBe('channel_failed')
    expect(refusalCode({ status: 'completed' })).toBeNull()
    expect(refusalCode({ status: 'accepted' })).toBeNull()
  })

  it('says who the answer goes out as, for every `reply_as` the channels declare', () => {
    expect(lineText(sendsAsLine('slack', 'person', '#ops', 'Bob'))).toContain('Replies as you')
    expect(sendsAsLine('slack', 'bot', '#ops', 'Bob').warn).toBe(true)
    expect(lineText(sendsAsLine('telegram', 'bot', 'DM', 'Jo'))).toContain('bot')
    expect(lineText(sendsAsLine('whatsapp', 'number', 'DM', 'Sam'))).toContain('business number')
    expect(lineText(sendsAsLine('slack', null, '#ops', 'Bob'))).toContain('Slack')
  })

  it('shows drafting while the thread says it prepares a draft', () => {
    expect(boxState({ channelDown: false, agent: 'idle', draftState: 'preparing', stopped: false, text: '', fromDraft: false })).toBe('drafting')
  })

  it('counts a waiting message in the tile of its project', () => {
    expect(waitTotal({ waiting_on_you: { approval: 1, question: 0, action_required: 0, conflict: 0, message: 2 } } as never)).toBe(3)
    expect(waitTotal({ waiting_on_you: { approval: 1, question: 0, action_required: 0, conflict: 0 } } as never)).toBe(1)
    // D-184: works in the same folder wait for nobody, whatever a machine of an earlier version says.
    expect(waitTotal({ waiting_on_you: { approval: 1, question: 0, action_required: 0, conflict: 2 } } as never)).toBe(1)
  })
})
