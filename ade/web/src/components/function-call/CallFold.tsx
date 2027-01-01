import { type ReactNode, useId, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import {
  CallRowChevron,
  CallRowMeta,
  CallRowText,
  type FunctionCallStatus,
  FunctionCallStatusIcon,
  type RowGlyphName,
} from './CallRow'
import type { CallOutcome } from './call-words'

export interface CallFoldProps {
  /** What is folded: `observe-run`, `attempts`, … */
  kind: string
  count: number
  status: FunctionCallStatus
  glyph: RowGlyphName
  passed?: boolean
  activity?: 'function' | 'observer-registration'
  title: string
  detail?: string | null
  line?: ReactNode
  lineTone?: 'alert'
  outcome?: readonly CallOutcome[]
  /** What the row says to someone who cannot see it. */
  label: string
  /** Stands under the row while it is folded (the agents of a batch). */
  always?: ReactNode
  /** The rows it folds, each still its own call with its own details. */
  children: ReactNode
  /** Open on mount (showcase surfaces, `defaultOpenCalls`). */
  defaultOpen?: boolean
  /** A member needs the reader (an approval, a landing): open and stay open. */
  forceOpen?: boolean
  /** Called when the reader opens it, to fetch placeholder members. */
  onOpen?: () => void
}

/** Several calls as one row of the same make, which opens to them. */
export function CallFold({
  kind,
  count,
  status,
  glyph,
  passed,
  activity = 'function',
  title,
  detail,
  line,
  lineTone,
  outcome = [],
  label,
  always,
  children,
  defaultOpen,
  forceOpen,
  onOpen,
}: CallFoldProps) {
  const [open, setOpen] = useState(!!defaultOpen || !!forceOpen)
  // Render-phase latch, like the group's landing reveal: the member's DOM
  // row must exist in the same render the request resolves.
  if (forceOpen && !open) setOpen(true)
  const listId = useId()
  const toggle = () => {
    if (!open) onOpen?.()
    setOpen((value) => !value)
  }
  return (
    <section
      className="function-call-surface chat-tool-row"
      data-message-role={kind}
      data-call-fold-count={count}
      data-expanded={open}
      data-function-status={status}
    >
      <div className="chat-tool-row__head">
        <Pressable
          onClick={toggle}
          aria-expanded={open}
          aria-controls={listId}
          aria-label={label}
          className="chat-tool-row__main"
          data-message-action={`toggle-${kind}`}
        >
          <FunctionCallStatusIcon
            status={status}
            glyph={glyph}
            passed={passed}
            kind={activity}
          />
          <CallRowText
            title={title}
            running={status === 'running'}
            detail={detail}
            line={line}
            lineTone={lineTone}
          />
          <CallRowMeta outcome={outcome} />
          <CallRowChevron open={open} />
        </Pressable>
      </div>
      {open ? (
        <div id={listId} className="chat-call-nested" data-call-fold-members="">
          {children}
        </div>
      ) : (
        always
      )}
    </section>
  )
}
