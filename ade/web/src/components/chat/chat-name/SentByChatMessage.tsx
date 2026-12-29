/*
 * The message of another agent, from T3 Code
 * (apps/web/src/components/chat/TimelineUserMessageRow.tsx and
 * markdownFindContext.ts), adapted.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import {
  Blocks,
  CalendarClock,
  type LucideIcon,
  MessagesSquare,
  Workflow,
} from '@iii-workers/icons'
import { type ReactNode, useCallback, useMemo, useState } from 'react'
import type { ObserverRegistration } from '@/components/observer-activity/model'
import { ObserverActivityCard } from '@/components/observer-activity/ObserverActivityCard'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ObserverIcon } from '@/components/ui/ObserverIcon'
import { Pressable } from '@/components/ui/Pressable'
import {
  fileMentionTitleText,
  mentionTitleText,
} from '@/hooks/use-conversations'
import { Markdown } from '@/lib/markdown'
import { useMentionView } from '@/lib/mentions/views'
import { splitMessageBlocks } from '@/lib/message-blocks'
import { requestPanelOpen } from '@/lib/panel-context'
import type { ChatSender, WorkerSender } from '@/lib/sessions/sender'
import { schedulePanelRequest } from '@/lib/started-by'
import { formatReplyClock } from '@/lib/turn-summary'
import { useExtMessageBlockRenderers, useExtPages } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import type { UserMessage } from '@/types/chat'
import { AttachmentChip } from '../AttachmentChip'
import { CopyMessageButton } from '../CopyMessageButton'
import { ChatName } from './ChatName'
import { FoldedMessageHeader } from './FoldedMessageHeader'

// An open tooltip marks its trigger; hovering its popup ends group-hover.
const ACTIONS_REVEAL_CLASS_NAME =
  'items-center text-xs tabular-nums opacity-0 transition-opacity duration-200 pointer-coarse:opacity-100 focus-within:opacity-100 group-hover:opacity-100 has-[[aria-describedby]]:opacity-100'

interface SentMessageProps {
  message: UserMessage
  /** The chat this is shown in: a message it sent itself says so. */
  sessionId?: string
  /** What the reader opened, by message id; outlives the row's time in the
   *  window. The list owns it, so it lasts as long as the chat is open. */
  folds?: Map<string, boolean>
  /** The reader is about to open or fold it: the list holds its place. */
  onFold?: () => void
  /** A jump lands on this message: it opens. */
  revealed?: boolean
}

/** The first line with words on it, mentions and files by their names; a
 *  message of files alone names them. `prose` is its text without the blocks
 *  workers draw: one that is nothing else says so. */
export function foldedSummary(
  message: UserMessage,
  prose = message.content,
): string {
  const line = prose.split(/\r?\n/).find((l) => l.trim().length > 0)
  if (line) return fileMentionTitleText(mentionTitleText(line)).trim()
  const files = (message.attachments ?? []).map((a) => a.name).join(', ')
  return files || (message.content.trim() ? 'Data from a worker' : '')
}

/** A message of another chat, under that chat's title of now. */
export function SentByChatMessage({
  sender,
  ...props
}: SentMessageProps & { sender: ChatSender }) {
  const self = sender.sessionId === props.sessionId
  const view = useMentionView('session', sender.sessionId, { readLive: false })
  const senderTitle =
    (view.status === 'ready'
      ? view.view.label
      : view.status === 'missing' && view.label) || sender.title?.trim()
  return (
    <SentMessage
      {...props}
      sentBy="chat"
      icon={MessagesSquare}
      label={self ? 'This chat wrote to itself' : senderTitle || 'Another chat'}
      fitLabel={self || !senderTitle}
      labelLink={
        self ? undefined : (
          <ChatName
            sessionId={sender.sessionId}
            fallbackTitle={sender.title}
            quiet
          />
        )
      }
    />
  )
}

const WORKER_ICONS: Record<WorkerSender['kind'], LucideIcon> = {
  schedule: CalendarClock,
  workflow: Workflow,
  worker: Blocks,
}
const WORKER_LABELS = { schedule: 'Schedule', workflow: 'Workflow' } as const

/**
 * A message a worker sent by itself. The prompt of a schedule or a workflow is
 * the same each time, so its name stands in the prompt's place.
 */
export function SentByWorkerMessage({
  sender,
  ...props
}: SentMessageProps & { sender: WorkerSender }) {
  const { kind, name, worker } = sender
  // A worker picks `name` freely, so the row names the worker itself.
  const known = kind === 'worker' ? worker : name
  const more = kind === 'worker' && name ? `, ${name}` : ''
  // Said, not only drawn: a name alone could be a chat's or a person's.
  const heading = known ? `From the ${kind} ${known}${more}` : `From a ${kind}`
  // A message has the fields a chat's `started_by` has.
  const schedule = schedulePanelRequest({ started_by: sender })
  const schedulePage = useExtPages().some((p) => p.id === schedule?.pageId)
  return (
    <SentMessage
      {...props}
      sentBy="worker"
      icon={WORKER_ICONS[kind]}
      label={kind === 'worker' ? worker : WORKER_LABELS[kind]}
      heading={heading}
      fitLabel={kind !== 'worker'}
      summary={kind === 'worker' ? undefined : name}
      action={
        // Without its id nothing says which one it was.
        schedule && schedulePage && known && sender.id ? (
          <Pressable
            title={heading}
            aria-label={`Open schedule ${known}`}
            onClick={() => requestPanelOpen(schedule)}
            className="cursor-pointer rounded-xs text-xs text-muted-foreground underline-offset-2 hover:underline focus-visible:underline"
          >
            Open schedule
          </Pressable>
        ) : undefined
      }
    />
  )
}

/** A message of a standing rule: the rule on the row, what happened inside. */
export function SentByRuleMessage({
  rule,
  registration,
  ...props
}: SentMessageProps & { rule: string; registration?: ObserverRegistration }) {
  return (
    <SentMessage
      {...props}
      sentBy="rule"
      icon={ObserverIcon}
      label="Rule"
      heading={`From the rule ${rule}`}
      fitLabel
      summary={rule}
    >
      <ObserverActivityCard
        notification={props.message}
        registration={registration}
      />
    </SentMessage>
  )
}

/**
 * Messages no person sent fold to one line, so the person's own messages
 * stay easy to find. Folded, the text stays in the page as `until-found`:
 * the browser's find reaches it and opens it.
 */
function SentMessage({
  message,
  sentBy,
  icon,
  label,
  heading = label,
  fitLabel,
  labelLink,
  summary,
  action,
  children,
  sessionId,
  folds,
  onFold,
  revealed = false,
}: SentMessageProps & {
  sentBy: 'chat' | 'worker' | 'rule'
  icon: LucideIcon
  /** Who sent it, on the row. */
  label: string
  /** The same in full: for a screen reader, and under the pointer. */
  heading?: string
  fitLabel: boolean
  labelLink?: ReactNode
  /** What stands on the row in place of the message's first line. */
  summary?: string
  /** Beside the time of an open message. */
  action?: ReactNode
  /** What an open message shows in place of its text. */
  children?: ReactNode
}) {
  const [expanded, setExpanded] = useState(
    () => folds?.get(message.id) ?? false,
  )
  const show = useCallback(
    (next: boolean) => {
      folds?.set(message.id, next)
      setExpanded(next)
    },
    [folds, message.id],
  )
  // In the render that brings the jump, so the landing measures the open row;
  // once per jump, so the reader can fold it again.
  const [landed, setLanded] = useState(false)
  if (revealed !== landed) {
    setLanded(revealed)
    if (revealed) show(true)
  }
  const foldRef = useCallback(
    (element: HTMLElement | null) => {
      if (!element) return
      // React writes `hidden` as a boolean, which the browser's find skips.
      if (expanded) element.removeAttribute('hidden')
      else element.setAttribute('hidden', 'until-found')
      const onReveal = () => show(true)
      element.addEventListener('beforematch', onReveal)
      return () => element.removeEventListener('beforematch', onReveal)
    },
    [expanded, show],
  )

  const blockRenderers = useExtMessageBlockRenderers()
  const { prose, blocks } = useMemo(
    () => splitMessageBlocks(message.content, blockRenderers),
    [message.content, blockRenderers],
  )
  const attachments = message.attachments ?? []

  return (
    <article
      className="chat-message group flex flex-col items-end gap-1"
      data-message-role={`sent-by-${sentBy}`}
    >
      <div
        className={cn(
          'relative min-w-0 max-w-[80%] rounded-2xl bg-surface text-ink',
          expanded && 'w-full',
        )}
      >
        {/* Outside the fold so a folded message still has a heading. */}
        <h3 className="sr-only select-none">{heading}</h3>
        <FoldedMessageHeader
          icon={icon}
          label={label}
          labelTitle={heading === label ? undefined : heading}
          fitLabel={fitLabel}
          summary={summary ?? foldedSummary(message, prose)}
          expanded={expanded}
          onToggle={() => {
            onFold?.()
            show(!expanded)
          }}
          labelLink={labelLink}
        />
        <div className="overflow-hidden rounded-b-2xl">
          {/* `until-found` hides what is inside, not the box's own padding. */}
          <div ref={foldRef} data-message-fold="">
            <div className="max-h-96 overflow-auto px-3 pb-3">
              {attachments.length > 0 ? (
                <div
                  className={cn('flex flex-wrap gap-2', prose.trim() && 'mb-2')}
                >
                  {attachments.map((attachment) => (
                    <AttachmentChip
                      key={attachment.id}
                      attachment={attachment}
                      sessionId={sessionId}
                      className="bg-background"
                    />
                  ))}
                </div>
              ) : null}
              {children}
              {!children && prose.trim() ? (
                <div className="chat-prose min-w-0 wrap-anywhere" dir="auto">
                  <Markdown>{prose}</Markdown>
                </div>
              ) : null}
              {blocks.map((block, index) => {
                const Block = blockRenderers.get(block.tag)?.render
                return Block ? (
                  // biome-ignore lint/suspicious/noArrayIndexKey: blocks are positional and never reorder
                  <Block key={index} {...block} sessionId={sessionId} />
                ) : null
              })}
            </div>
          </div>
        </div>
      </div>
      {expanded ? (
        <div
          className={cn(
            'flex w-full max-w-[80%] justify-end gap-2 pe-1',
            ACTIONS_REVEAL_CLASS_NAME,
          )}
        >
          {action}
          <Tooltip>
            <TooltipTrigger
              render={
                <span className="text-xs text-muted-foreground tabular-nums">
                  {formatReplyClock(message.createdAt)}
                </span>
              }
            />
            <TooltipContent side="top">When the message arrived</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger
              render={
                <CopyMessageButton
                  text={message.content}
                  attachments={attachments}
                  sessionId={sessionId}
                />
              }
            />
            <TooltipContent side="top">Copy message</TooltipContent>
          </Tooltip>
        </div>
      ) : null}
    </article>
  )
}
