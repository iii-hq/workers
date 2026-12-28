// From T3 Code (MIT), see ade/NOTICE.
import { type ReactNode, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import { KeyCombo } from '@/components/ui/KeyCombo'

/** Where a comment or an answer is written. What is in it is kept outside. */
export function CommentForm({
  text,
  onText,
  label,
  submit,
  why,
  discards = false,
  help,
  onSubmit,
  onCancel,
}: {
  text: string
  onText: (text: string) => void
  label: string
  /** The word on the button. */
  submit: string
  /** Why it can't be sent now. */
  why?: string
  /** Cancelling throws the text away: Escape then only leaves the field. */
  discards?: boolean
  /** Below the field. */
  help?: ReactNode
  /** While a promise runs, nothing can be sent a second time. */
  onSubmit: () => void | Promise<void>
  onCancel: () => void
}) {
  const [sending, setSending] = useState(false)
  const reason = useId()
  const waits = sending ? undefined : why
  const send = async () => {
    if (sending || why || !text.trim()) return
    setSending(true)
    try {
      await onSubmit()
    } finally {
      setSending(false)
    }
  }
  return (
    <form
      className="flex flex-col gap-1.5"
      onSubmit={(event) => event.preventDefault()}
    >
      <Textarea
        autoFocus
        value={text}
        aria-label={label}
        placeholder="Write a comment…"
        dir="auto"
        onChange={(event) => onText(event.currentTarget.value)}
        onKeyDown={(event) => {
          // Not the Escape or Enter of an input method.
          if (event.nativeEvent.isComposing) return
          if (event.key === 'Escape') {
            event.preventDefault()
            event.stopPropagation()
            if (discards && text.trim()) event.currentTarget.blur()
            else onCancel()
          } else if (
            event.key === 'Enter' &&
            (event.metaKey || event.ctrlKey)
          ) {
            event.preventDefault()
            void send()
          }
        }}
      />
      {help}
      <div className="flex flex-wrap items-center justify-end gap-1.5">
        <span className="mr-auto text-meta text-ink-ghost">
          {waits ? (
            <span id={reason}>{waits}</span>
          ) : (
            <>
              <KeyCombo binding="mod+enter" /> to send
            </>
          )}
        </span>
        <Button size="xs" variant="ghost" onClick={onCancel}>
          {discards && text.trim() ? 'Discard' : 'Cancel'}
        </Button>
        <Button
          size="xs"
          disabled={sending || !!why || !text.trim()}
          aria-describedby={waits ? reason : undefined}
          onClick={() => void send()}
        >
          {sending ? 'Sending…' : submit}
        </Button>
      </div>
    </form>
  )
}
