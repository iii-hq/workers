import { Copy } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { DrawnCheck } from '@/components/chat/ChatGlyphs'
import { Button } from '@/components/shadcn/button'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { copyTextToClipboard } from '@/lib/clipboard'
import type { CallOutcome } from './call-words'
import './call-sheet.css'

/**
 * An opened call on a phone, when what it holds does not fit in the
 * conversation: a full-height sheet whose body scrolls by itself, with what
 * the call was at the top and what can be done with it at the foot.
 */
export function CallSheet({
  open,
  onOpenChange,
  title,
  subject,
  icon,
  state,
  tone,
  size = [],
  facts,
  children,
  actions,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: ReactNode
  /** What the title was about, whole: a path, an address, a command. */
  subject?: string
  icon: ReactNode
  /** How it stands, in a word or two. */
  state: string
  tone?: 'alert'
  /** "+6 −3", for a change. */
  size?: readonly CallOutcome[]
  facts?: string | null
  children: ReactNode
  actions?: ReactNode
}) {
  return (
    <BottomSheet open={open} onOpenChange={onOpenChange}>
      <BottomSheetContent
        data-call-sheet=""
        heading={<span className="line-clamp-2 break-words">{title}</span>}
      >
        {subject ? (
          <p className="chat-call-sheet__subject" data-call-sheet-subject="">
            {subject}
          </p>
        ) : null}
        <p className="chat-call-sheet__status" role="status">
          {icon}
          <span className="chat-call-sheet__state" data-tone={tone}>
            {state}
          </span>
          {size.map((part) => (
            <span
              key={part.text}
              className="chat-tool-row__outcome font-geist-mono text-body"
              data-tone={part.tone}
            >
              {part.text}
            </span>
          ))}
          {facts ? <span>{facts}</span> : null}
        </p>
        <div className="chat-call-sheet__body function-call-surface">
          {children}
        </div>
        {actions ? (
          <div className="chat-call-sheet__foot">{actions}</div>
        ) : null}
      </BottomSheetContent>
    </BottomSheet>
  )
}

/** Copies, and says so where the thumb is. */
export function SheetCopyButton({
  label,
  text,
  disabled,
}: {
  label: string
  text: () => string
  disabled?: boolean
}) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (
    <Button
      variant="secondary"
      size="touch"
      className="min-w-0 flex-1"
      disabled={disabled}
      data-message-action="copy-call"
      onClick={() => {
        void copyTextToClipboard(text()).then((ok) => {
          if (!ok) return
          setCopied(true)
          window.clearTimeout(timer.current)
          timer.current = window.setTimeout(() => setCopied(false), 1200)
        })
      }}
    >
      {copied ? (
        <DrawnCheck className="size-4 text-ok" />
      ) : (
        <Copy aria-hidden />
      )}
      {copied ? 'Copied' : label}
    </Button>
  )
}
