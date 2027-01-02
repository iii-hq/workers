/**
 * iii's chats in the shape the lineage from T3 Code expects: which chat each
 * came from and as what, T3's words for its state, and the times of a
 * sub-agent's last turn.
 */

import type {
  ContextSubagentItem,
  NestedSubagentItem,
  SubagentTurn,
} from '@/lib/backend/context-items'
import {
  isAwaitingAnswer,
  isWaitingOnAnswer,
  isWaitingOnObserver,
} from '@/lib/chat-activity'
import {
  isSideChat,
  SIDE_CHAT_QUESTION_KEY,
  type SideChatRow,
  sideChatOf,
} from '@/lib/chat-aside'
import type { IIIConnectionState } from '@/lib/iii-client'
import type { Conversation, ObserverWaiting } from '@/types/chat'
import {
  deriveSubagentVisualStatus,
  type SubagentVisualStatus,
  subagentName,
} from '../active-subagents'
import type { ThreadShell } from './threadRelationships'

/** A sub-agent as `harness::context-items` lists it. */
export interface EngineSubagent
  extends Omit<ContextSubagentItem, 'descendants'> {
  /** Older engines omitted this count. */
  descendants?: number
  parent_session_id?: string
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
  nestedSubagents?: readonly NestedSubagentItem[]
  /** The last turn of each sub-agent, as the engine read them. */
  turns?: readonly SubagentTurn[]
  /** The chats an observer will notify, for those this tab has not loaded. */
  observerWaiting?: ReadonlyMap<string, ObserverWaiting>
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
  nestedSubagents = [],
  turns = [],
  observerWaiting,
}: LineageThreadsInput): ThreadShell[] {
  const fromEngine = (item: EngineSubagent, from: string, parent: string) =>
    engineThread(item, from, parent, {
      connectionState,
      waitsOnObserver: observerWaiting?.has(item.session_id) === true,
    })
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
            startedAt: null,
            completedAt: null,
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
  const listed = new Map<string, EngineSubagent>()
  for (const item of [...engineSubagents, ...nestedSubagents]) {
    if (!listed.has(item.session_id)) listed.set(item.session_id, item)
  }
  const known = (id: string) => held.has(id) || listed.has(id)
  for (const item of listed.values()) {
    const parent = item.parent_session_id ?? current.id
    const conversation = held.get(item.session_id)
    const source = item.forked_from
    const from = source && known(source) ? source : parent
    if (!conversation) {
      threads.push(fromEngine(item, from, parent))
      continue
    }
    const { parentThreadId, relationshipToParent } = lineageOf(conversation)
    if (isSideChat(conversation) || (parentThreadId && known(parentThreadId)))
      continue
    const index = threads.findIndex(({ id }) => id === conversation.id)
    if (index < 0) continue
    if (!parentThreadId) {
      if (conversation.hierarchyResolved === true) continue
      // A new placeholder has neither a spawn link nor a turn yet.
      if (conversation.status === 'idle' && !conversation.hydrated) {
        threads[index] = fromEngine(item, from, parent)
        continue
      }
    }
    threads[index] = conversationThread(conversation, connectionState, {
      parentThreadId: from,
      relationshipToParent:
        relationshipToParent ?? (source ? 'fork' : 'subagent'),
    })
  }
  const turnOf = new Map(turns.map((turn) => [turn.session_id, turn]))
  return threads.map((thread) => ({
    ...thread,
    ...turnTimes(thread.status, turnOf.get(thread.id)),
  }))
}

/**
 * The times of an agent's last turn, or none: a turn read before the agent's
 * state changed says nothing about the state it is in now.
 */
function turnTimes(
  status: string,
  turn: SubagentTurn | undefined,
): Pick<ThreadShell, 'startedAt' | 'completedAt'> {
  const ended = turn?.ended_at_ms ?? null
  const says =
    status === 'running' || status === 'waiting'
      ? ended === null
      : ['completed', 'failed', 'limited', 'interrupted'].includes(status) &&
        ended !== null
  return turn && says
    ? { startedAt: turn.started_at_ms, completedAt: ended }
    : { startedAt: null, completedAt: null }
}

function conversationThread(
  conversation: Conversation,
  connectionState: IIIConnectionState,
  lineage = lineageOf(conversation),
): ThreadShell {
  const { id, title } = conversation
  const isSubagent = lineage.relationshipToParent === 'subagent'
  // Only a live transcript can reveal a question before the turn ends.
  const needsAnswer =
    isSubagent &&
    isWaitingOnAnswer(
      conversation,
      conversation.status === 'working' && conversation.hydrated === true,
    )
  const status = isSubagent
    ? needsAnswer
      ? 'waiting'
      : subagentStatus(conversation, connectionState)
    : chatStatus(conversation, connectionState)
  const name = isSubagent ? subagentName(conversation) : null
  return {
    id,
    title,
    status,
    createdAt: conversation.createdAt,
    updatedAt: conversation.updatedAt,
    startedAt: null,
    completedAt: null,
    lineage,
    ...(name && name !== title ? { name } : {}),
    conversation,
    needsAnswer,
    spawnedBy:
      conversation.parentId ??
      (isSubagent ? (lineage.parentThreadId ?? undefined) : undefined),
  }
}

function engineThread(
  item: EngineSubagent,
  parentId: string,
  spawnedBy: string,
  now: { connectionState: IIIConnectionState; waitsOnObserver: boolean },
): ThreadShell {
  const status = engineStatus(item)
  return {
    id: item.session_id,
    title: item.title,
    status: item.awaiting_answer
      ? 'waiting'
      : UNFINISHED.has(status)
        ? // As for a loaded one: what it does now is not known.
          now.connectionState === 'connected'
          ? status
          : 'disconnected'
        : status === 'completed' && now.waitsOnObserver
          ? 'waiting'
          : status,
    working: status === 'running' || item.status === 'running',
    needsAnswer: item.awaiting_answer,
    spawnedBy,
    createdAt: item.started_at_ms || null,
    updatedAt: item.ended_at_ms ?? null,
    startedAt: null,
    completedAt: null,
    lineage: {
      parentThreadId: parentId,
      relationshipToParent: item.forked_from ? 'fork' : 'subagent',
    },
    ...(item.display && item.display !== item.title
      ? { name: item.display }
      : {}),
  }
}

/** The states a turn can still leave. */
const UNFINISHED: ReadonlySet<string> = new Set([
  'running',
  'waiting',
  'pending',
])

const THREAD_STATUS: Record<SubagentVisualStatus, string> = {
  queued: 'pending',
  working: 'running',
  waiting: 'waiting',
  completed: 'completed',
  failed: 'failed',
  limited: 'limited',
  stopped: 'interrupted',
  disconnected: 'disconnected',
}

/** The phase the harness writes while a turn waits on an approval or a call. */
const PARKED_REASON = 'waiting for pending calls'

function subagentStatus(
  conversation: Conversation,
  connectionState: IIIConnectionState,
): string {
  if (isWaitingOnObserver(conversation)) return 'waiting'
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
  if (isWaitingOnObserver(conversation)) return 'waiting'
  return conversation.status === 'done' ? 'completed' : 'idle'
}

/** `running`, `done` or `failed`; older engines also said `cancelled`. */
function engineStatus({ status, phase }: EngineSubagent): string {
  if (phase === 'stopped') return 'interrupted'
  if (phase === 'waiting') return 'waiting'
  if (phase === 'queued') return 'pending'
  if (/cancel|stop/.test(status)) return 'interrupted'
  if (/fail|error/.test(status)) return 'failed'
  return /running|working|queued|waiting|started/.test(status)
    ? 'running'
    : 'completed'
}
