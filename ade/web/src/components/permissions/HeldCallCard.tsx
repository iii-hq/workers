import { Folder } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { homePath } from '@/lib/conversation-import'
import type { FunctionCallMessage } from '@/types/chat'
import { CallRequest } from './CallRequest'
import { callNeedKey, needMarks, needWords } from './needs-you'
import {
  RequestBox,
  RequestCard,
  RequestMarks,
  RequestRow,
  RequestText,
  WaitingRow,
} from './RequestCard'
import { useNeedsYouContext } from './use-needs-you'

/**
 * A function call the approval gate holds, in the transcript. The request it
 * shows is drawn by `FunctionCallCard`, which knows what may be hidden and what
 * was cut; here it gets its words and its place in the queue. With several
 * waiting, only the one the bar answers is open.
 */
export function HeldCallCard({
  message,
  agentWords,
  workingDir,
  onManageFilesystemAccess,
  request,
  children,
  footer,
}: {
  message: FunctionCallMessage
  /** What the agent says the call is for; never the request itself. */
  agentWords?: string
  workingDir?: string | null
  onManageFilesystemAccess?: () => void
  /** What is sent, and what of it is not shown. Absent when the preview says
   *  all of it. */
  request?: { value: unknown; hint?: string }
  /** The worker's own preview of the request. */
  children?: ReactNode
  /** The function's id, and the raw request a press away. */
  footer?: ReactNode
}) {
  const needsYou = useNeedsYouContext()
  const key = callNeedKey(message)
  const at = needsYou?.needs.findIndex((need) => need.key === key) ?? -1
  const need = needsYou?.needs[at]
  const { sessionId = '', functionCallId = '', filesystemAccess } = message
  const asked = need ?? {
    kind: 'call' as const,
    key,
    messageId: message.id,
    message: { ...message, sessionId, functionCallId },
    askedAt: 0,
  }
  const words = needWords(asked)
  const who = need ? (needsYou?.whoAsks(need) ?? null) : null
  const attributes = {
    'data-message-id': message.id,
    'data-message-role': 'function-call',
    'data-function-id': message.functionId,
    'data-function-status': 'pending',
  }

  if (needsYou && need && needsYou.active?.key !== key)
    return (
      <WaitingRow
        {...attributes}
        words={words}
        detail={[
          `Waiting · ${at + 1} of ${needsYou.needs.length}`,
          who ? `Sub-agent · ${who}` : null,
        ]
          .filter(Boolean)
          .join(' · ')}
        onClick={() => needsYou.select(key)}
      />
    )

  return (
    <RequestCard
      {...attributes}
      words={words}
      who={who}
      tabIndex={-1}
      aria-label={`action required for ${message.functionId}${message.namespace ? ` in namespace ${message.namespace}` : ''}`}
    >
      {message.namespace ? (
        <RequestText>
          In namespace{' '}
          <span className="font-geist-mono text-body">{message.namespace}</span>
        </RequestText>
      ) : null}
      {filesystemAccess ? (
        <>
          <RequestText>
            The approved function reached this folder and paused before
            accessing it.
          </RequestText>
          <RequestBox>
            <span className="text-ink-faint">{message.functionId}</span>
            {'\n'}
            {filesystemAccess.attemptedPath ?? filesystemAccess.requestedRoot}
          </RequestBox>
          <p className="flex gap-2.5 px-3 text-sm text-ink-faint">
            <Folder aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
            <span className="min-w-0 wrap-anywhere">
              {workingDir
                ? `Outside this chat’s folder. ${homePath(workingDir)} is always allowed.`
                : 'Outside this chat’s folder.'}
              {filesystemAccess.onceOnly
                ? ' A call in another namespace gets the folder for one call only.'
                : ''}
            </span>
          </p>
          {onManageFilesystemAccess ? (
            <RequestRow onClick={onManageFilesystemAccess}>
              Manage filesystem access
            </RequestRow>
          ) : null}
        </>
      ) : (
        <>
          {agentWords ? (
            <RequestText>
              <span className="text-ink-faint">Agent says: </span>
              {agentWords}
            </RequestText>
          ) : null}
          {request ? (
            <CallRequest
              value={request.value}
              command={words.glyph === 'command'}
            />
          ) : null}
          {request?.hint ? (
            <p className="px-3 text-body text-ink-faint">
              {request.hint.charAt(0).toUpperCase() + request.hint.slice(1)}.
            </p>
          ) : null}
          <div className="mx-3 min-w-0 empty:hidden">{children}</div>
          <RequestMarks marks={needMarks(asked)} />
          {footer ? <div className="-mb-2 min-w-0 px-3">{footer}</div> : null}
        </>
      )}
    </RequestCard>
  )
}
