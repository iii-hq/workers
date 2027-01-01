import {
  Ban,
  Bot,
  Box,
  Braces,
  Brain,
  ChevronRight,
  CircleAlert,
  CircleStop,
  Database,
  Eye,
  EyeOff,
  FilePlus,
  FileSearch,
  FileX,
  FolderInput,
  FolderTree,
  Globe,
  type IconComponent,
  Layers,
  ListChecks,
  Loader2,
  PenLine,
  RadioTower,
  Route,
  ScanSearch,
  SearchCode,
  SquareFunction,
  SquareTerminal,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { DrawnCheck } from '@/components/chat/ChatGlyphs'
import { StatusDot } from '@/components/ui/StatusDot'
import { cn } from '@/lib/utils'
import type { CallGlyphName, CallOutcome } from './call-words'

/**
 * The parts of a call's one quiet row, shared by the call itself and by the
 * rows that fold several calls: a glyph that is also the status, the words,
 * how it came out, and the chevron. No card, no fill: see `tool-group.css`.
 */

export type FunctionCallStatus = 'pending' | 'running' | 'error' | 'done'

/** What the row says it is, beside the glyphs a call's words name. */
export type RowGlyphName =
  | CallGlyphName
  | 'observe'
  | 'event'
  | 'unobserve'
  | 'stopped'
  | 'steps'

const GLYPHS: Record<RowGlyphName, IconComponent> = {
  read: FileSearch,
  search: SearchCode,
  edit: PenLine,
  create: FilePlus,
  delete: FileX,
  move: FolderInput,
  folder: FolderTree,
  command: SquareTerminal,
  web: Globe,
  'web-search': ScanSearch,
  function: SquareFunction,
  models: Route,
  data: Database,
  sandbox: Box,
  memory: Brain,
  agent: Bot,
  plan: ListChecks,
  other: Braces,
  observe: RadioTower,
  event: Eye,
  unobserve: EyeOff,
  stopped: CircleStop,
  steps: Layers,
}

/**
 * All status glyphs occupy one persistent slot. A state attribute changes
 * which layer is visible, giving CSS both the outgoing and incoming glyphs
 * for the spinner -> settled handoff without delaying the real state. Settled,
 * the slot holds what the call was (a file, a command, a search); a command
 * that worked draws a check, a refused call the sign for it.
 */
export function FunctionCallStatusIcon({
  status,
  waiting = false,
  glyph = 'other',
  passed = false,
  denied = false,
  kind,
}: {
  status: FunctionCallStatus
  /** A settled call whose card still waits on the person wears the
   *  waiting dot, not its glyph. */
  waiting?: boolean
  glyph?: RowGlyphName
  passed?: boolean
  denied?: boolean
  /** The activity this row stands for, for whoever reads the page. */
  kind?: 'function' | 'observer-registration' | 'observer-fired'
}) {
  const Glyph = GLYPHS[glyph]
  return (
    <span
      aria-hidden="true"
      className="activity-status-icon chat-tool-row__status"
      data-status={waiting && status === 'done' ? 'pending' : status}
      data-timeline-activity-kind={kind}
      data-call-glyph={glyph}
    >
      <span data-activity-status-layer="pending">
        <StatusDot tone="warn" />
      </span>
      <span data-activity-status-layer="running">
        <Loader2
          strokeWidth={2}
          className={cn(
            'size-4 text-ink-faint motion-reduce:animate-none',
            status === 'running' && 'animate-spin',
          )}
        />
      </span>
      <span data-activity-status-layer="error">
        {denied ? (
          <Ban className="size-4 text-ink-faint" />
        ) : (
          <CircleAlert className="size-4 text-alert" />
        )}
      </span>
      <span data-activity-status-layer="done">
        {passed ? (
          <DrawnCheck active={status === 'done'} className="size-4 text-ok" />
        ) : (
          <Glyph className="size-4 text-ink-faint" />
        )}
      </span>
    </span>
  )
}

/** The words of a row: the title, what it was about in mono, and a second
 *  line that opens its own height track, so a failure reason can arrive under
 *  a title already on screen. */
export function CallRowText({
  title,
  running = false,
  titleHint,
  detail,
  detailHint,
  line,
  lineTone,
}: {
  title: ReactNode
  running?: boolean
  /** The title uncut, for a pointer that rests on it. */
  titleHint?: string
  detail?: string | null
  detailHint?: string
  line?: ReactNode
  lineTone?: 'alert'
}) {
  return (
    <div className="chat-tool-row__text">
      <div className="chat-tool-row__line">
        <div className="chat-tool-row__title">
          <span
            className={cn(running && 'function-call-shimmer')}
            title={titleHint || undefined}
          >
            {title}
          </span>
        </div>
        {detail ? (
          <div className="chat-tool-row__object">
            <span data-mono="true" title={detailHint ?? detail}>
              {detail}
            </span>
          </div>
        ) : null}
      </div>
      <div
        className="chat-tool-row__subtitle"
        data-visible={line != null}
        data-tone={lineTone}
        aria-hidden={line == null}
      >
        <span title={typeof line === 'string' ? line : undefined}>{line}</span>
      </div>
    </div>
  )
}

/** How it came out, and how long it took. A narrow row keeps the outcome
 *  and lets the time go; the opened call has both. */
export function CallRowMeta({
  outcome,
  time,
}: {
  outcome: readonly CallOutcome[]
  time?: string | null
}) {
  if (outcome.length === 0 && !time) return null
  return (
    <span className="chat-tool-row__meta">
      {outcome.map((part) => (
        <span
          key={part.text}
          className="chat-tool-row__outcome"
          data-tone={part.tone}
        >
          {part.text}
        </span>
      ))}
      {time ? (
        <span
          className="chat-tool-row__time"
          data-alone={outcome.length === 0 || undefined}
        >
          {outcome.length > 0 ? ' · ' : null}
          {time}
        </span>
      ) : null}
    </span>
  )
}

/** Right when the row is closed, down when it is open under itself. */
export function CallRowChevron({ open }: { open?: boolean }) {
  return (
    <ChevronRight
      aria-hidden
      className="chat-tool-row__chevron size-4"
      data-open={open ? 'true' : undefined}
    />
  )
}
