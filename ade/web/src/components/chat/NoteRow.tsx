import { ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

/**
 * One quiet line about the conversation itself (a folder that changed, the
 * skills the agent was handed, a note to the model), as the calls are drawn:
 * an icon, the words, what they are about, and a chevron. What it holds opens
 * under it. Nobody has to act on it.
 */
export function NoteRow({
  kind,
  icon,
  label,
  detail,
  title,
  name,
  children,
}: {
  kind: string
  icon: ReactNode
  label: ReactNode
  /** What the row is about; it gives way first when the line is short. */
  detail?: ReactNode
  /** The whole line, for a pointer that rests on a cut one. */
  title?: string
  /** What the row opens, for its accessible name: "working directory details". */
  name: string
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const id = useId()
  return (
    <div className="chat-note" data-note-kind={kind} data-expanded={open}>
      <Pressable
        className="chat-quiet-row w-full"
        aria-expanded={open}
        aria-controls={id}
        aria-label={`${open ? 'Hide' : 'Show'} ${name}`}
        title={title}
        onClick={() => setOpen((value) => !value)}
      >
        <span aria-hidden className="flex shrink-0 [&_svg]:size-4">
          {icon}
        </span>
        <span
          data-message-summary
          className="flex min-w-0 flex-1 items-baseline gap-2"
        >
          <span
            className={cn('chat-note__label', detail ? 'shrink-0' : 'truncate')}
          >
            {label}
          </span>
          {detail ? (
            <span className="flex min-w-0 items-center gap-1.5 overflow-hidden text-body">
              {detail}
            </span>
          ) : null}
        </span>
        <ChevronRight
          aria-hidden
          className="chat-note__chevron size-3.5 shrink-0"
        />
      </Pressable>
      <div
        id={id}
        className="chat-note__fold"
        data-open={open || undefined}
        inert={open ? undefined : true}
      >
        <div className="chat-note__body">{children}</div>
      </div>
    </div>
  )
}
