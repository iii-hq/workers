import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type { HeldCall, HeldCallDecision } from '@/lib/backend/types'

/** A card that has just come up takes no click for this long: it may appear
 *  under a pointer that is still pressing something else. */
export const SETTLE_MS = 1_000

/** Characters that show as nothing, or turn the text around them. */
const UNSEEN = /[\p{Cf}\p{Default_Ignorable_Code_Point}\u0085\u2028\u2029]/gu

/** `text` as it is, with every character that would not show written out. */
export function readable(text: string): string {
  return text.replace(UNSEEN, (char) => {
    const code = (char.codePointAt(0) ?? 0).toString(16)
    return code.length > 4 ? `\\u{${code}}` : `\\u${code.padStart(4, '0')}`
  })
}

/** Every character in the order it is written: right-to-left letters would
 *  otherwise turn the signs beside them round. */
const IN_ORDER = { direction: 'ltr', unicodeBidi: 'bidi-override' } as const

/** Whether the element `ref` is on holds more than it shows. */
function useOverflows() {
  const ref = useRef<HTMLElement>(null)
  const [overflows, setOverflows] = useState(false)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const measure = () =>
      setOverflows(element.scrollHeight > element.clientHeight)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  return { ref, overflows }
}

interface HeldCallCardProps {
  messageId: string
  call: HeldCall
  onAnswer: (decision: HeldCallDecision) => Promise<void>
}

/**
 * A call the harness holds until the person answers its card. It shows what
 * the harness asks about, word for word: the function, where it runs and what
 * it is given. Render it with the card's id as key.
 */
export function HeldCallCard({ messageId, call, onAnswer }: HeldCallCardProps) {
  const [settled, setSettled] = useState(false)
  const [sending, setSending] = useState<HeldCallDecision | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { ref: request, overflows } = useOverflows()
  const name = readable(call.functionId)

  useEffect(() => {
    const timer = setTimeout(() => setSettled(true), SETTLE_MS)
    return () => clearTimeout(timer)
  }, [])

  const answer = async (decision: HeldCallDecision) => {
    if (!settled || sending) return
    setSending(decision)
    setError(null)
    try {
      // The card goes once the harness has the answer; until then the buttons
      // stay as they are.
      await onAnswer(decision)
    } catch (cause) {
      setSending(null)
      setError(cause instanceof Error ? cause.message : String(cause))
    }
  }
  const idle = !settled || sending !== null

  return (
    <section
      className="function-call-surface chat-tool-row"
      data-message-id={messageId}
      data-message-role="function-call"
      data-function-id={call.functionId}
      data-expanded={true}
      data-held-call=""
      aria-label={`action required for ${name}`}
      tabIndex={-1}
      data-function-status="pending"
    >
      <div className="flex flex-col gap-1 px-3 pt-3">
        <p
          className="break-words font-inter text-body text-ink"
          style={IN_ORDER}
        >
          {readable(call.what)}
        </p>
        <p
          className="break-all font-mono text-xs text-ink-faint"
          style={IN_ORDER}
        >
          {name}
        </p>
      </div>
      <section
        ref={request}
        aria-label="request"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a long request scrolls, also by keyboard.
        tabIndex={0}
        className="code-theme-editor mx-3 my-2.5 max-h-72 overflow-auto rounded-lg border border-edge bg-(--code-surface) px-4 py-3"
      >
        <pre className="whitespace-pre-wrap break-words" style={IN_ORDER}>
          {readable(call.input)}
        </pre>
      </section>
      {overflows ? (
        <p className="px-3 pb-2.5 font-inter text-body text-ink-faint">
          Scroll to read all of it.
        </p>
      ) : null}
      <div className="flex flex-col gap-2 border-t border-edge px-3 py-2.5">
        <p className="font-inter text-body text-ink-faint">
          {call.truncated
            ? 'This request is too long to show whole, so it cannot be approved here.'
            : 'Asked by the conversation’s limits. It runs only once you approve it.'}
        </p>
        <div className="flex items-center gap-2" data-approval-actions="">
          {call.truncated ? null : (
            <Button
              data-message-action="approve"
              onClick={() => void answer('allow')}
              disabled={idle}
            >
              {sending === 'allow' ? 'approving…' : 'approve'}
            </Button>
          )}
          <Button
            variant="secondary"
            data-message-action="deny"
            onClick={() => void answer('deny')}
            disabled={idle}
          >
            {sending === 'deny' ? 'denying…' : 'deny'}
          </Button>
          {call.always && !call.truncated ? (
            <Button
              variant="secondary"
              onClick={() => void answer('always')}
              disabled={idle}
            >
              {sending === 'always' ? 'saving…' : readable(call.always)}
            </Button>
          ) : null}
        </div>
        {error ? (
          <div role="alert" className="font-inter text-body text-warn">
            {error}
          </div>
        ) : null}
      </div>
    </section>
  )
}
