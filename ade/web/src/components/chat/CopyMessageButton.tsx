import { Copy } from '@iii-workers/icons'
import { motion, useReducedMotion } from 'motion/react'
import { forwardRef, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { copyPromptWithAttachments } from '@/lib/attachments/prompt-clipboard'
import { copyTextToClipboard } from '@/lib/clipboard'
import { messagesToMarkdown, startMarkdownDownload } from '@/lib/export-session'
import { cn } from '@/lib/utils'
import type { AssistantMessage, Attachment } from '@/types/chat'
import { DrawnCheck } from './ChatGlyphs'

const actionClassName =
  'chat-message-action relative flex size-12 shrink-0 cursor-pointer items-center justify-center text-ink-ghost hover:text-ink sm:size-5'

// The tap-scale needs a motion element; Pressable keeps the shared focus ring.
const MotionPressable = motion.create(Pressable)

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/**
 * Copy affordance for a chat message — the PaneShell copy idiom (12px
 * Copy→Check flip on success, nothing on failure) lifted to a message
 * header. Visibility is the parent's job (hover/focus opacity classes);
 * this component only copies and flips.
 */
export const CopyMessageButton = forwardRef<
  HTMLButtonElement,
  {
    /** A thunk defers building large payloads (e.g. serialized function calls)
 until the click, keeping streaming re-renders free. */
    text: string | (() => string)
    /** Accessible name while idle; flips to "copied". The caller wraps
 the button in a `Hint` for the hover label. */
    label?: string
    className?: string
    /** Files sent with the message: they go on the clipboard beside the
 words, so the prompt pastes whole into another chat's composer. */
    attachments?: readonly Attachment[]
    /** The session the attachments' stored bytes belong to. */
    sessionId?: string
  }
>(function CopyMessageButton(
  { text, label = 'copy message', className, attachments, sessionId },
  ref,
) {
  const [copied, setCopied] = useState(false)
  const reduceMotion = useReducedMotion()
  const copy = () => {
    const value = typeof text === 'function' ? text() : text
    const flip = (ok: boolean) => {
      if (!ok) return
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1200)
    }
    if (attachments && attachments.length > 0) {
      flip(copyPromptWithAttachments(value, attachments, sessionId))
      return
    }
    void copyTextToClipboard(value).then(flip)
  }
  return (
    <MotionPressable
      ref={ref}
      whileTap={reduceMotion ? undefined : { scale: 0.9 }}
      data-message-action="copy"
      data-copied={copied || undefined}
      onClick={copy}
      className={cn(actionClassName, className)}
      aria-label={copied ? 'copied' : label}
    >
      <span
        className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
        aria-hidden="true"
      />
      {copied ? (
        <DrawnCheck className="size-4 shrink-0" drawOnMount />
      ) : (
        <Copy className="size-4 shrink-0" aria-hidden />
      )}
    </MotionPressable>
  )
})

/** Save one reply as a Markdown file, named after its id and the moment. */
export function downloadReply(message: AssistantMessage): void {
  const stamp = new Date(message.createdAt || Date.now())
    .toISOString()
    .slice(0, 16)
    .replace(/[:T]/g, '-')
  startMarkdownDownload(
    messagesToMarkdown([message]),
    `iii-reply-${message.id.slice(0, 8)}-${stamp}.md`,
  )
}
