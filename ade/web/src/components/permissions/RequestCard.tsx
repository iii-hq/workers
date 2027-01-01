import {
  Bot,
  ChevronRight,
  CircleQuestionMark,
  FilePen,
  FileSearch,
  Folder,
  Globe,
  Info,
  MessageSquareText,
  Search,
  SquareFunction,
  SquareTerminal,
  TriangleAlert,
} from '@iii-workers/icons'
import type { ComponentProps, ReactNode } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import type { RequestMark } from '@/lib/backend/ask-entries'
import { cn } from '@/lib/utils'
import type { NeedGlyph, NeedWords } from './needs-you'

const GLYPH = {
  command: SquareTerminal,
  terminal: SquareTerminal,
  edit: FilePen,
  read: FileSearch,
  search: Search,
  web: Globe,
  function: SquareFunction,
  agent: Bot,
  folder: Folder,
  message: MessageSquareText,
  question: CircleQuestionMark,
} as const satisfies Record<NeedGlyph, unknown>

/** What kind of request it is, on the amber square that only a request that
 *  waits on the person wears. */
export function RequestTile({
  glyph,
  size = 'md',
  quiet = false,
}: {
  glyph: NeedGlyph
  size?: 'sm' | 'md'
  /** An outline: it waits, and is not the one being answered. */
  quiet?: boolean
}) {
  const Glyph = GLYPH[glyph]
  return (
    <span
      aria-hidden="true"
      className={cn(
        'flex shrink-0 items-center justify-center rounded-lg text-attention',
        size === 'md' ? 'size-9' : 'size-8',
        quiet ? 'border border-attention-edge' : 'bg-attention-tile',
      )}
    >
      <Glyph className={size === 'md' ? 'size-5' : 'size-4'} />
    </span>
  )
}

/** The sub-agent a request came from. */
export function Asker({ name }: { name: string }) {
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-body text-ink-faint">
      <Bot aria-hidden="true" className="size-4 shrink-0" />
      <span className="min-w-0 truncate">Sub-agent · {name}</span>
    </span>
  )
}

interface RequestCardProps extends Omit<ComponentProps<'section'>, 'title'> {
  words: Pick<NeedWords, 'glyph' | 'kind' | 'title'>
  who?: string | null
}

/**
 * A request in the transcript: what is asked, in words, over exactly what
 * would run. It carries no button of its own; the bar at the foot of the chat
 * answers it.
 */
export function RequestCard({
  words,
  who,
  children,
  className,
  ...props
}: RequestCardProps) {
  return (
    <section
      data-request-card=""
      className={cn(
        // A batch of calls reaches past the text by its rows' hover wash.
        'mx-(--call-inset,0px) flex min-w-0 flex-col gap-2.5 overflow-hidden rounded-xl border border-attention-edge bg-attention-surface py-3 font-inter text-ink outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
        className,
      )}
      {...props}
    >
      <div className="flex min-w-0 gap-3 px-3">
        <RequestTile glyph={words.glyph} />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="text-body font-medium text-attention">
            {words.kind}
          </span>
          <span
            data-request-title=""
            className="text-base font-semibold wrap-anywhere"
          >
            {words.title}
          </span>
          {who ? <Asker name={who} /> : null}
        </div>
      </div>
      {children}
    </section>
  )
}

/** Exactly what would run: mono on the canvas. */
export function RequestBox({ className, ...props }: ComponentProps<'div'>) {
  return (
    <div
      data-request-box=""
      className={cn(
        'mx-3 min-w-0 overflow-hidden rounded-lg border border-edge bg-background px-3 py-2.5 font-geist-mono text-body wrap-anywhere whitespace-pre-wrap text-ink',
        className,
      )}
      {...props}
    />
  )
}

export function RequestText({ children }: { children: ReactNode }) {
  return (
    <p className="px-3 text-sm text-pretty wrap-anywhere text-ink">
      {children}
    </p>
  )
}

const MARK_TONE = {
  info: 'text-ink-faint',
  caution: 'text-attention',
  danger: 'text-alert',
} as const

/** What to look at before saying yes, the worst first. */
export function RequestMarks({
  marks,
  glyph,
  className,
}: {
  marks: readonly RequestMark[]
  /** Beside a mark that warns of nothing: what the request is. */
  glyph?: NeedGlyph
  className?: string
}) {
  if (marks.length === 0) return null
  const Plain = glyph ? GLYPH[glyph] : Info
  return (
    <ul className={cn('flex flex-col gap-1.5 px-3', className)}>
      {marks.map((mark) => {
        const Glyph = mark.tone === 'info' ? Plain : TriangleAlert
        return (
          <li key={mark.mark} className="flex min-w-0 gap-2.5 text-sm">
            <Glyph
              aria-hidden="true"
              className={cn('mt-0.5 size-4 shrink-0', MARK_TONE[mark.tone])}
            />
            <span
              className={cn(
                'min-w-0 text-pretty wrap-anywhere',
                mark.tone === 'info' ? 'text-ink-faint' : 'text-ink',
              )}
            >
              {mark.tone === 'danger' ? (
                <span className="sr-only">Danger: </span>
              ) : null}
              {mark.text}
            </span>
          </li>
        )
      })}
    </ul>
  )
}

/** A full-width row at the foot of a card: "Show raw", "Show all · 24 lines". */
export function RequestRow({
  children,
  className,
  ...props
}: ComponentProps<'button'>) {
  return (
    <Pressable
      className={cn(
        '-my-1 flex min-h-11 w-full items-center gap-2.5 px-3 text-left text-sm text-ink hover:bg-surface-hover focus-visible:ring-inset',
        className,
      )}
      {...props}
    >
      <span className="min-w-0 flex-1">{children}</span>
      <ChevronRight
        aria-hidden="true"
        className="size-4 shrink-0 text-ink-faint"
      />
    </Pressable>
  )
}

/** A request that waits behind the one being answered. Pressing it brings it
 *  to the bar; it decides nothing. */
export function WaitingRow({
  words,
  detail,
  className,
  ...props
}: Omit<ComponentProps<'button'>, 'title'> & {
  words: Pick<NeedWords, 'glyph' | 'title'>
  detail: string
}) {
  return (
    <Pressable
      data-request-waiting=""
      className={cn(
        'flex min-h-13 w-full min-w-0 items-center gap-3 rounded-lg px-(--call-inset,0px) py-1 text-left font-inter hover:bg-surface-hover',
        className,
      )}
      {...props}
    >
      <RequestTile glyph={words.glyph} quiet />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-medium text-ink">
          {words.title}
        </span>
        <span className="truncate text-body text-ink-faint">{detail}</span>
      </span>
      <ChevronRight
        aria-hidden="true"
        className="size-4 shrink-0 text-ink-faint"
      />
    </Pressable>
  )
}
