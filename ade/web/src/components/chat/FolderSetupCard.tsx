/**
 * What happens while a folder is made for a chat: a heading with the time, a
 * row for each step, and what the person can do about it.
 *
 * Adapted from T3 Code (apps/web/src/components/chat/WorktreeSetupCard.tsx),
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 * iii: the steps carry their own names, and the clock is the page's.
 */
import {
  Check,
  ChevronDown,
  ChevronRight,
  Circle,
  CircleAlert,
  Laptop,
  Loader2,
  Minus,
  RotateCcw,
  X,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import type { FolderSetup, SetupStep } from '@/lib/folder-setup'
import { cn } from '@/lib/utils'
import { formatModelWaitElapsed } from './ModelWaitingIndicator'
import './thinking-motion.css'

export interface SetupWords {
  running: string
  done: string
  /** It is there, but a step of it failed. */
  incomplete: string
  failed: string
  cancelled: string
}

export const WORKTREE_WORDS: SetupWords = {
  running: 'Setting up worktree…',
  done: 'Worktree ready',
  incomplete: 'Worktree ready, but not everything worked',
  failed: 'Worktree setup failed',
  cancelled: 'Worktree setup cancelled',
}

function useNow(ticking: boolean): number {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    if (!ticking) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 100)
    return () => window.clearInterval(timer)
  }, [ticking])
  return now
}

function elapsed(from: number | undefined, to: number | undefined) {
  return from === undefined || to === undefined
    ? null
    : formatModelWaitElapsed(Math.max(0, to - from))
}

const STEP_ICON: Record<SetupStep['status'], ReactNode> = {
  done: <Check aria-hidden className="size-4" />,
  running: <Loader2 aria-hidden className="size-4 motion-safe:animate-spin" />,
  failed: <X aria-hidden className="size-4" />,
  warning: <CircleAlert aria-hidden className="size-4" />,
  skipped: <Minus aria-hidden className="size-4" />,
  pending: <Circle aria-hidden className="size-4" />,
}
const STEP_TONE: Record<SetupStep['status'], string> = {
  done: 'text-ink-faint',
  running: 'text-ink-faint',
  skipped: 'text-ink-faint',
  failed: 'text-alert',
  warning: 'text-warn',
  pending: 'text-ink-faint opacity-40',
}
/** Icons say it to the eye; these say it to everybody else. */
const STEP_WORD: Record<SetupStep['status'], string> = {
  done: 'done',
  running: 'running',
  skipped: 'skipped',
  failed: 'failed',
  warning: 'done, with a remark',
  pending: 'waiting',
}

function Row({
  icon,
  tone,
  label,
  shimmer = false,
  aside,
  time,
}: {
  icon: ReactNode
  tone: string
  label: ReactNode
  shimmer?: boolean
  aside?: string
  time: string | null
}) {
  return (
    <div
      className={cn(
        'flex min-h-7 min-w-0 items-center gap-2 font-sans text-body',
        tone,
      )}
    >
      <span className="shrink-0">{icon}</span>
      <span className={cn('min-w-0 truncate', shimmer && 'thinking-shimmer')}>
        {label}
      </span>
      <span className="ml-auto flex min-w-0 shrink items-center gap-2 pl-3 text-xs text-ink-ghost tabular-nums">
        {aside ? <span className="min-w-0 truncate">{aside}</span> : null}
        {time ? <span className="shrink-0 font-mono">{time}</span> : null}
      </span>
    </div>
  )
}

function StepRow({ step, end }: { step: SetupStep; end: number }) {
  const running = step.status === 'running'
  const timed = step.status !== 'pending' && step.status !== 'skipped'
  const aside =
    running && step.percent !== undefined ? `${step.percent}%` : step.detail
  return (
    <li
      data-setup-step={step.id}
      data-setup-status={step.status}
      aria-label={[step.label, STEP_WORD[step.status], aside]
        .filter(Boolean)
        .join(', ')}
    >
      <Row
        icon={STEP_ICON[step.status]}
        tone={STEP_TONE[step.status]}
        label={step.label}
        shimmer={running}
        aside={aside ?? (step.status === 'skipped' ? 'skipped' : undefined)}
        // A step that the end of it all interrupted stops with it.
        time={timed ? elapsed(step.startedAt, step.endedAt ?? end) : null}
      />
      {step.tail?.length && (running || step.status === 'failed') ? (
        <pre
          className={cn(
            'mb-1 ml-6 overflow-hidden rounded-md border border-border px-2.5 py-1.5 font-mono text-xs select-text',
            step.status === 'failed'
              ? 'bg-alert-muted text-alert'
              : 'text-ink-faint',
          )}
        >
          {step.tail.slice(-4).map((line, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: four fixed lines.
            <div key={at} className="truncate">
              {line || '\u00a0'}
            </div>
          ))}
        </pre>
      ) : null}
    </li>
  )
}

function heading(setup: FolderSetup, words: SetupWords): string {
  if (setup.phase !== 'done') return words[setup.phase]
  return setup.steps.some((step) => step.status === 'failed')
    ? words.incomplete
    : words.done
}

export function FolderSetupCard({
  setup,
  words = WORKTREE_WORDS,
  onCancel,
  onWorkLocally,
  onTryAgain,
}: {
  setup: FolderSetup
  words?: SetupWords
  /** Ends it, also once it failed: the message goes back. */
  onCancel?: () => void
  /** Goes on in the project's own folder, while it runs or after it failed. */
  onWorkLocally?: () => void
  /** Another try, after it failed. */
  onTryAgain?: () => void
}) {
  const running = setup.phase === 'running'
  const now = useNow(running)
  const end = setup.endedAt ?? now
  const [open, setOpen] = useState(false)
  const label = heading(setup, words)
  const incomplete = label === words.incomplete
  const facts = [
    ['Branch', setup.branch],
    ['From', setup.base],
    ['Folder', setup.path],
  ].filter((fact): fact is [string, string] => Boolean(fact[1]))
  // Done is one line; its steps are behind "Details".
  const stepsShown = setup.phase !== 'done' || open
  const tone =
    setup.phase === 'failed'
      ? 'text-alert'
      : incomplete
        ? 'text-warn'
        : 'text-ink-faint'
  return (
    <section
      aria-label={label}
      data-setup-phase={setup.phase}
      className="w-full max-w-xl min-w-0"
    >
      {/* Said once for each phase, not with every percent. */}
      <span role="status" className="sr-only">
        {label}
      </span>
      <div className={cn(stepsShown && 'mb-1 border-b border-border pb-1')}>
        <Row
          icon={
            running
              ? STEP_ICON.running
              : setup.phase === 'done'
                ? STEP_ICON[incomplete ? 'warning' : 'done']
                : STEP_ICON.failed
          }
          tone={cn('font-medium', tone)}
          label={label}
          shimmer={running}
          time={elapsed(setup.startedAt, end)}
        />
      </div>
      {stepsShown ? (
        <ol className="m-0 list-none p-0">
          {setup.steps.map((step) => (
            <StepRow key={step.id} step={step} end={end} />
          ))}
        </ol>
      ) : null}
      {setup.phase === 'failed' && setup.error ? (
        <p className="mt-1 ml-6 text-xs wrap-anywhere text-ink-faint">
          {setup.error}
        </p>
      ) : null}
      <div className="mt-0.5 ml-4 flex flex-wrap items-center gap-0.5">
        <Button
          type="button"
          size="xs"
          variant="quiet"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? <ChevronDown aria-hidden /> : <ChevronRight aria-hidden />}
          Details
        </Button>
        {onTryAgain && setup.phase === 'failed' ? (
          <Button type="button" size="xs" variant="quiet" onClick={onTryAgain}>
            <RotateCcw aria-hidden />
            Try again
          </Button>
        ) : null}
        {onWorkLocally && setup.phase !== 'done' ? (
          <Button
            type="button"
            size="xs"
            variant="quiet"
            onClick={onWorkLocally}
          >
            <Laptop aria-hidden />
            Work locally
          </Button>
        ) : null}
        {onCancel && setup.phase !== 'done' ? (
          <Button type="button" size="xs" variant="quiet" onClick={onCancel}>
            <X aria-hidden />
            Cancel
          </Button>
        ) : null}
      </div>
      {open && facts.length > 0 ? (
        <dl className="mt-1 ml-6 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs text-ink-faint">
          {facts.map(([name, value]) => (
            <div key={name} className="contents">
              <dt>{name}</dt>
              <dd className="m-0 min-w-0 font-mono text-ink">
                <MiddleTruncatePath path={value} keepMono />
              </dd>
            </div>
          ))}
        </dl>
      ) : null}
    </section>
  )
}
