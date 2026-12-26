/**
 * iii's chats in the shape the lineage from T3 Code expects: which chat each
 * came from and as what, and T3's words for its state.
 */
import { isAwaitingAnswer, isWaitingOnObserver } from '@/lib/chat-activity'
import {
  isSideChat,
  SIDE_CHAT_QUESTION_KEY,
  type SideChatRow,
  sideChatOf,
} from '@/lib/chat-aside'
import type { IIIConnectionState } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'
import {
  deriveSubagentVisualStatus,
  type SubagentVisualStatus,
  subagentName,
} from '../active-subagents'
import type { ThreadShell } from './threadRelationships'

/** A sub-agent as `harness::context-items` lists it. */
export interface EngineSubagent {
  session_id: string
  title: string
  status: string
  display?: string
  started_at_ms: number
  ended_at_ms?: number
  /** The sub-agents under it, at any depth. */
  descendants?: number
}

export interface LineageThreadsInput {
  conversation: Conversation
  conversations: readonly Conversation[]
  connectionState: IIIConnectionState
  /**
   * The chat's side chats as the pane lists them. Absent where the engine has
   * no side chats: none are drawn, at any depth.
   */
  sideChats?: readonly SideChatRow[]
  engineSubagents?: readonly EngineSubagent[]
}

/**
 * The chat this one came from. A fork copies its source's metadata, the spawn
 * link included, so `forkedFrom` is asked before `parentId`: the fork of a
 * sub-agent is a fork, not one more sub-agent.
 */
export function lineageOf(conversation: Conversation): ThreadShell['lineage'] {
  const side = sideChatOf(conversation)
  const from = side ?? conversation.forkedFrom ?? conversation.parentId
  if (!from || from === conversation.id)
    return { parentThreadId: null, relationshipToParent: null }
  return {
    parentThreadId: from,
    relationshipToParent: side || conversation.forkedFrom ? 'fork' : 'subagent',
    ...(side ? { sideChat: true } : {}),
  }
}

export function lineageThreads({
  conversation: current,
  conversations,
  connectionState,
  sideChats,
  engineSubagents = [],
}: LineageThreadsInput): ThreadShell[] {
  const threads = [conversationThread(current, connectionState)]
  const held = new Map([[current.id, current]])
  for (const conversation of conversations) {
    if (conversation.id === current.id || conversation.draft) continue
    held.set(conversation.id, conversation)
    const { sideChat, parentThreadId } = lineageOf(conversation)
    if (
      sideChat &&
      // This chat's own come from the pane, which knows the ones being
      // deleted. A decision's side chat belongs to its decision.
      (!sideChats ||
        parentThreadId === current.id ||
        SIDE_CHAT_QUESTION_KEY in (conversation.sessionMetadata ?? {}))
    )
      continue
    threads.push(conversationThread(conversation, connectionState))
  }

  for (const row of sideChats ?? []) {
    const conversation = held.get(row.id)
    threads.push({
      ...(conversation
        ? conversationThread(conversation, connectionState)
        : {
            id: row.id,
            status: row.running ? 'running' : 'idle',
            updatedAt: row.updatedAt,
          }),
      title: row.title,
      createdAt: row.createdAt,
      messageCount: row.messageCount,
      lineage: {
        parentThreadId: current.id,
        relationshipToParent: 'fork',
        sideChat: true,
      },
    })
  }

  // Sub-agents this tab has not loaded, and the fork of a deleted one, which
  // the engine still counts here: it stays reachable under this chat.
  const listed = new Set(engineSubagents.map(({ session_id }) => session_id))
  for (const item of engineSubagents) {
    const conversation = held.get(item.session_id)
    if (!conversation) {
      threads.push(engineThread(item, current.id))
      continue
    }
    const { parentThreadId, relationshipToParent } = lineageOf(conversation)
    if (
      isSideChat(conversation) ||
      (parentThreadId &&
        (held.has(parentThreadId) || listed.has(parentThreadId)))
    )
      continue
    const index = threads.findIndex(({ id }) => id === conversation.id)
    const thread = threads[index]
    if (!thread) continue
    if (!parentThreadId) {
      // A chat that was just created says who started it only with its
      // metadata. The engine knows until then.
      if (conversation.hierarchyResolved !== true)
        threads[index] = engineThread(item, current.id)
    } else
      threads[index] = {
        ...thread,
        lineage: { parentThreadId: current.id, relationshipToParent },
      }
  }
  return threads
}

function conversationThread(
  conversation: Conversation,
  connectionState: IIIConnectionState,
): ThreadShell {
  const { id, title } = conversation
  const lineage = lineageOf(conversation)
  const isSubagent = lineage.relationshipToParent === 'subagent'
  const status = isSubagent
    ? subagentStatus(conversation, connectionState)
    : chatStatus(conversation, connectionState)
  const name = isSubagent ? subagentName(conversation) : null
  return {
    id,
    title,
    status,
    createdAt: conversation.createdAt,
    updatedAt: conversation.updatedAt,
    lineage,
    ...(name && name !== title ? { name } : {}),
    conversation,
  }
}

function engineThread(item: EngineSubagent, parentId: string): ThreadShell {
  return {
    id: item.session_id,
    title: item.title,
    status: engineStatus(item.status),
    createdAt: item.started_at_ms || null,
    updatedAt: item.ended_at_ms ?? null,
    lineage: { parentThreadId: parentId, relationshipToParent: 'subagent' },
    ...(item.display && item.display !== item.title
      ? { name: item.display }
      : {}),
  }
}

const THREAD_STATUS: Record<SubagentVisualStatus, string> = {
  queued: 'pending',
  working: 'running',
  waiting: 'waiting',
  completed: 'completed',
  failed: 'failed',
  stopped: 'interrupted',
  disconnected: 'disconnected',
}

/** The phase the harness writes while a turn waits on an approval or a call. */
const PARKED_REASON = 'waiting for pending calls'

function subagentStatus(
  conversation: Conversation,
  connectionState: IIIConnectionState,
): string {
  // A question nobody answered is not finished, whatever the turn says.
  if (isAwaitingAnswer(conversation) || isWaitingOnObserver(conversation))
    return 'waiting'
  const status = deriveSubagentVisualStatus(conversation, connectionState)
  if (conversation.status === 'working') {
    // "waiting for <model>" is the phase of every reply being written, and
    // "stopping" stands until the turn has ended: both are work.
    if (status === 'stopped') return 'running'
    if (status === 'waiting' && conversation.statusReason !== PARKED_REASON)
      return 'running'
  }
  return THREAD_STATUS[status]
}

/** A chat of its own is idle until its first turn, never queued. */
function chatStatus(
  conversation: Conversation,
  connectionState: IIIConnectionState,
): string {
  if (conversation.status === 'error') return 'failed'
  if (conversation.status === 'working')
    return connectionState === 'connected' ? 'running' : 'disconnected'
  if (isAwaitingAnswer(conversation)) return 'waiting'
  return conversation.status === 'done' ? 'completed' : 'idle'
}

/** `running`, `done` or `failed`; older engines also said `cancelled`. */
function engineStatus(status: string): string {
  if (/cancel|stop/.test(status)) return 'interrupted'
  if (/fail|error/.test(status)) return 'failed'
  return /running|working|queued|waiting|started/.test(status)
    ? 'running'
    : 'completed'
}
