/*
 * The message of another agent, from T3 Code
 * (apps/web/src/components/chat/TimelineUserMessageRow.tsx and
 * markdownFindContext.ts), adapted.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { MessagesSquare } from '@iii-workers/icons'
import { useCallback, useMemo, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  fileMentionTitleText,
  mentionTitleText,
} from '@/hooks/use-conversations'
import { Markdown } from '@/lib/markdown'
import { useMentionView } from '@/lib/mentions/views'
import { splitMessageBlocks } from '@/lib/message-blocks'
import type { ChatSender } from '@/lib/sessions/sender'
import { formatReplyClock } from '@/lib/turn-summary'
import { useExtMessageBlockRenderers } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import type { UserMessage } from '@/types/chat'
import { AttachmentChip } from '../AttachmentChip'
import { CopyMessageButton } from '../CopyMessageButton'
import { ChatName } from './ChatName'
import { FoldedMessageHeader } from './FoldedMessageHeader'

// An open tooltip marks its trigger; hovering its popup ends group-hover.
const ACTIONS_REVEAL_CLASS_NAME =
  'items-center text-xs tabular-nums opacity-0 transition-opacity duration-200 pointer-coarse:opacity-100 focus-within:opacity-100 group-hover:opacity-100 has-[[aria-describedby]]:opacity-100'

interface SentByChatMessageProps {
  message: UserMessage
  sender: ChatSender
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

/**
 * Messages from other chats fold to one line, so the person's own messages
 * stay easy to find. Folded, the text stays in the page as `until-found`:
 * the browser's find reaches it and opens it.
 */
export function SentByChatMessage({
  message,
  sender,
  sessionId,
  folds,
  onFold,
  revealed = false,
}: SentByChatMessageProps) {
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

  const self = sender.sessionId === sessionId
  const view = useMentionView('session', sender.sessionId, { readLive: false })
  const senderTitle =
    (view.status === 'ready'
      ? view.view.label
      : view.status === 'missing' && view.label) || sender.title?.trim()
  // Said, not only drawn: a chat may be called anything.
  const [label, heading] = self
    ? ['This chat wrote to itself', 'This chat wrote to itself']
    : senderTitle
      ? [`Chat “${senderTitle}”`, `From the chat “${senderTitle}”`]
      : ['Another chat', 'From another chat']
  const name = (
    <ChatName sessionId={sender.sessionId} fallbackTitle={sender.title} />
  )

  const blockRenderers = useExtMessageBlockRenderers()
  const { prose, blocks } = useMemo(
    () => splitMessageBlocks(message.content, blockRenderers),
    [message.content, blockRenderers],
  )
  const attachments = message.attachments ?? []
  const copy = (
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
  )

  return (
    <article
      className="chat-message group @container flex flex-col items-end gap-1"
      data-message-role="sent-by-chat"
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
          icon={MessagesSquare}
          label={label}
          fitLabel={self || !senderTitle}
          summary={foldedSummary(message, prose)}
          expanded={expanded}
          onToggle={() => {
            onFold?.()
            show(!expanded)
          }}
          labelLink={
            self ? undefined : senderTitle ? (
              // The word stays whole when a long name is cut.
              <>
                <span className="shrink-0 whitespace-pre" title={heading}>
                  Chat “
                </span>
                {name}
                <span className="shrink-0">”</span>
              </>
            ) : (
              name
            )
          }
          trailing={
            expanded ? undefined : (
              <span className={cn('flex', ACTIONS_REVEAL_CLASS_NAME)}>
                {copy}
              </span>
            )
          }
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
              {prose.trim() ? (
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
          {copy}
        </div>
      ) : null}
    </article>
  )
}
