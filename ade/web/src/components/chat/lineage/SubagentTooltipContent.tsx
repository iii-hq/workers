/**
 * From T3 Code (apps/web/src/components/chat/SubagentTooltipContent.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's tokens, icons and model names; icons at
 * 16 px, the console's smallest, where T3 has 12; the last words are read when
 * the card opens, since no list carries them; for every chat, not sub-agents
 * alone; without the title, which the hover card and the Details dialog each
 * draw; and without the project, which in iii an agent always shares with the
 * chat that started it.
 */
import {
  Check,
  CircleDashed,
  CircleX,
  Folder,
  GitBranch,
  Terminal,
  Zap,
} from '@iii-workers/icons'
import { Skeleton } from '@/components/ui/Skeleton'
import { useWorktreeBinding } from '@/hooks/use-worktree-binding'
import { sideChatLock } from '@/lib/chat-aside'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { cn } from '@/lib/utils'
import { type Conversation, SPEED_STANDARD } from '@/types/chat'
import { HarnessMark } from '../HarnessMark'
import {
  formatEffortLabel,
  modelNameFromId,
} from '../model-picker-presentation'
import { speedLabel } from '../SpeedControl'
import { AgentElapsed } from './AgentElapsed'
import { useLastWords } from './last-words'
import {
  type LineageHarness,
  threadRelationshipStatusLabel,
} from './ThreadRelationshipIcon'
import type { ThreadShell } from './threadRelationships'

const ROW = 'flex min-w-0 items-center gap-2'
const ICON = 'size-4 shrink-0'

export interface SubagentTooltipContentProps {
  threadId: string
  thread: ThreadShell | null
  status: string | null
  harness?: LineageHarness
  /** The folder of the chat it belongs to: another one is worth a line. */
  parentWorkingDir?: string | null
}

export function SubagentTooltipContent({
  threadId,
  thread,
  status,
  harness,
  parentWorkingDir,
}: SubagentTooltipContentProps) {
  const working =
    status === 'running' || status === 'pending' || status === 'waiting'
  // Kept for a state that has an end; an agent at work says more by the minute.
  const words = useLastWords(threadId, working ? null : thread?.updatedAt)
  const model = modelText(thread?.conversation)
  const speed = speedLabel(thread?.conversation?.speed ?? SPEED_STANDARD)
  const StatusIcon =
    status === 'failed'
      ? CircleX
      : status === 'completed'
        ? Check
        : CircleDashed
  const workingDir = thread?.conversation?.workingDir
  const elsewhere =
    workingDir && parentWorkingDir && workingDir !== parentWorkingDir
      ? workingDir
      : null
  const worktrees = useConversationsCtxOptional()?.worktreeAvailable !== false
  const branch = useWorktreeBinding(elsewhere, worktrees, 0)?.branch
  const WorkspaceIcon = branch ? GitBranch : Folder
  return (
    <div className="grid min-w-0 gap-1.5 text-xs text-ink-faint">
      {harness || model ? (
        <div className={ROW}>
          {harness ? <HarnessMark harness={harness} /> : null}
          <span className="min-w-0 truncate text-ink">
            {model || harness?.name}
          </span>
          {speed ? (
            <span className="inline-flex shrink-0 items-center gap-1">
              <Zap aria-hidden className={ICON} />
              {speed}
            </span>
          ) : null}
        </div>
      ) : null}
      <div className="flex min-w-0 items-center justify-between gap-4">
        <span
          className={cn(
            'inline-flex items-center gap-1 font-medium',
            working
              ? 'text-accent-ink'
              : status === 'limited'
                ? 'text-warn'
                : status === 'failed'
                  ? 'text-alert-strong'
                  : status === 'completed'
                    ? 'text-ok'
                    : 'text-ink-faint',
          )}
        >
          <StatusIcon aria-hidden className={ICON} />
          {threadRelationshipStatusLabel(status)}
        </span>
        {thread?.lineage.relationshipToParent === 'subagent' ? (
          <AgentElapsed agent={thread} />
        ) : null}
      </div>
      {elsewhere ? (
        <div className={ROW}>
          <WorkspaceIcon aria-hidden className={ICON} />
          <span className="sr-only">{branch ? 'Branch' : 'Folder'}</span>
          <span className="min-w-0 truncate" dir="auto">
            {branch ?? elsewhere.replace(/\/+$/, '').split('/').pop()}
          </span>
        </div>
      ) : null}
      {words.phase === 'loading' ? (
        <Skeleton className="h-3 w-40" />
      ) : (
        <div className="flex min-w-0 items-start gap-2">
          <Terminal aria-hidden className={ICON} />
          <span className="line-clamp-3 min-w-0 break-words" dir="auto">
            {words.phase === 'failed'
              ? 'Its last message could not be read.'
              : (words.text ?? 'Nothing said yet.')}
          </span>
        </div>
      )}
    </div>
  )
}

/** "GPT-6.3 Astra · High", without an effort nobody recorded. */
function modelText(conversation: Conversation | undefined): string {
  const lock = sideChatLock(conversation)
  const model = lock?.model ?? conversation?.model
  const effort = lock?.thinkingLevel ?? conversation?.thinkingLevel ?? ''
  return [model ? modelNameFromId(model) : '', formatEffortLabel(effort)]
    .filter(Boolean)
    .join(' · ')
}
