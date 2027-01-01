import {
  spawnRequestSchema,
  spawnResponseSchema,
} from '@/components/chat/harness/parsers'
import { SpawnActivityDisplay } from '@/components/chat/harness/SpawnView'
import {
  displayedSubagentActivity,
  resolveChildSessionId,
  type SubagentActivityKind,
} from '@/components/chat/harness/subagent-activity'
import { unwrapEnvelope } from '@/components/chat/sandbox/parsers'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { FunctionCallMessage } from '@/types/chat'
import { CallFold, type CallFoldProps } from './CallFold'
import type { CallOutcome } from './call-words'

/** What the head counts: who is still at it, and who needs the reader. */
export function agentRunSummary(
  activities: readonly SubagentActivityKind[],
): CallOutcome[] {
  const over: ReadonlySet<SubagentActivityKind> = new Set([
    'ended',
    'stopped',
    'error',
    'disconnected',
  ])
  const active = activities.filter((activity) => !over.has(activity)).length
  const attention = activities.filter((activity) => activity === 'error').length
  return [
    ...(active > 0 ? [{ text: `${active} active` }] : []),
    ...(attention > 0
      ? [
          {
            text: `${attention} ${attention === 1 ? 'needs' : 'need'} attention`,
            tone: 'alert' as const,
          },
        ]
      : []),
  ]
}

/**
 * Sub-agents sent together: one head over a list of who they are and what
 * each is doing, each row the way into its conversation. Opening the head
 * shows the calls that sent them.
 */
export function AgentRunCard({
  calls,
  children,
  ...fold
}: {
  calls: readonly FunctionCallMessage[]
} & Pick<CallFoldProps, 'children' | 'defaultOpen' | 'forceOpen' | 'onOpen'>) {
  const ctx = useConversationsCtxOptional()
  const conversations = ctx?.conversationRecords ?? ctx?.conversations ?? []
  const activities = calls.flatMap((call) => {
    const response = spawnResponseSchema.safeParse(unwrapEnvelope(call.output))
    const request = spawnRequestSchema.safeParse(unwrapEnvelope(call.input))
    const id = resolveChildSessionId({
      responseSessionId: response.success
        ? response.data.child_session_id
        : undefined,
      requestSessionId: request.success ? request.data.session_id : undefined,
      parentSessionId: call.sessionId,
      functionCallId: call.functionCallId,
      conversations,
    })
    const child = conversations.find((conversation) => conversation.id === id)
    return child
      ? [displayedSubagentActivity(child, null, ctx?.connectionState)]
      : []
  })
  const title = `${calls.length} sub-agents`
  const summary = agentRunSummary(activities)
  return (
    <CallFold
      {...fold}
      kind="agent-run"
      count={calls.length}
      status="done"
      glyph="agent"
      title={title}
      outcome={summary}
      label={`${[title, ...summary.map((part) => part.text)].join(', ')} · show each call`}
      always={
        <div className="chat-agent-list">
          {calls.map((call) => (
            <SpawnActivityDisplay
              key={call.id}
              input={unwrapEnvelope(call.input)}
              output={
                call.output != null ? unwrapEnvelope(call.output) : undefined
              }
              parentSessionId={call.sessionId}
              functionCallId={call.functionCallId}
            />
          ))}
        </div>
      }
    >
      {children}
    </CallFold>
  )
}
