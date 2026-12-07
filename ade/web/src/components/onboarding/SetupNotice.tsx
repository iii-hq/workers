import { Check, LoaderCircle, Scale, X } from 'lucide-react'
import type * as React from 'react'
import { type AutoSetup, joinTitles } from '@/lib/onboarding/auto'
import { servesUsableModels } from '@/lib/onboarding/plan'
import { cn } from '@/lib/utils'
import { Button } from './controls'
import type { TourState } from './ExploreStep'
import { LogGlyph, seconds, useNow } from './parts'
import {
  type ActivityEntry,
  type MachineSnapshot,
  SLOW_STEP_MS,
} from './use-onboarding'

/**
 * Where setup after the Models step has got to: `running` wires what
 * follows from it (the judge), `done` and `failed` are how that ended.
 */
export type AutoSetupPhase = 'running' | 'done' | 'failed'

/** The judge a finished setup left answering, or why there is none. */
export type JudgeOutcome =
  | { kind: 'answering'; title: string; via?: string }
  | { kind: 'failed'; title: string; error: string }
  | { kind: 'none' }

/**
 * Setup that needed no questions, said in the corner while the chat is
 * already usable behind it: what was found on this machine, each engine
 * action as it runs, then what the person has and where to add more. The
 * wizard is still one click away; nothing here blocks the composer.
 */
export function SetupNotice({
  phase,
  setup,
  snapshot,
  activity,
  judge,
  tour,
  onTour,
  onAddProvider,
  onOpenSetup,
  onDismiss,
  onSkipStep,
  className,
}: {
  phase: AutoSetupPhase
  setup: AutoSetup | null
  snapshot: MachineSnapshot
  activity: readonly ActivityEntry[]
  judge: JudgeOutcome
  tour: TourState
  onTour: () => void
  onAddProvider: () => void
  onOpenSetup: () => void
  onDismiss: () => void
  onSkipStep: () => void
  className?: string
}) {
  const busy = phase === 'running'
  const now = useNow(busy)
  const serving = (snapshot.providers ?? []).filter(servesUsableModels)
  const models = serving.reduce((sum, state) => sum + state.modelCount, 0)
  const found = [
    ...(setup?.serving ?? []),
    ...(setup?.connect ?? []).map(({ choice }) => choice),
  ]
  const foundTitles = joinTitles(found.map((choice) => choice.title))
  // The names setup uses everywhere (`Claude Code`), not the router's own
  // (`Claude (subscription)`), for a provider it knows.
  const known = new Map(
    found.map((choice) => [choice.providerId, choice.title]),
  )
  const servingTitles = joinTitles(
    serving.map((state) => known.get(state.id) ?? state.title),
  )
  const failure = [...activity]
    .reverse()
    .find((entry) => entry.status === 'failed')
  const running = activity.find((entry) => entry.status === 'running')

  const title =
    phase === 'running'
      ? 'Setting up'
      : phase === 'done'
        ? 'Ready to chat'
        : 'Setup needs you'

  return (
    <section
      aria-label="Setup"
      className={cn(
        'flex w-full flex-col gap-3 rounded-xl bg-popover p-4 font-inter text-sm leading-5 text-ink shadow-floating ring-1 ring-popover-edge',
        className,
      )}
    >
      <header className="flex items-start gap-2.5">
        <span className="flex h-5 w-4 shrink-0 items-center justify-center">
          {busy ? (
            <LoaderCircle
              strokeWidth={1.75}
              className="size-4 animate-spin text-ink-faint motion-reduce:animate-none"
              aria-hidden
            />
          ) : phase === 'done' ? (
            <Check className="size-4 text-ok" strokeWidth={2} aria-hidden />
          ) : (
            <span className="size-1.5 rounded-full bg-warn" aria-hidden />
          )}
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h2 className="font-medium text-ink">{title}</h2>
          {/* Announced as it changes; the seconds stay out of it. */}
          <p
            role="status"
            aria-live="polite"
            className="text-pretty text-ink-faint"
          >
            {phase === 'running' ? (
              setup?.judge?.via ? (
                <>
                  Setting up {setup.judge.option.title} as your decision model,
                  through your {setup.judge.option.via?.title} sign-in.
                </>
              ) : (
                <>{foundTitles} is connected. Finishing setup.</>
              )
            ) : phase === 'done' ? (
              <>
                {servingTitles || foundTitles}{' '}
                {serving.length > 1 ? 'are' : 'is'} connected
                {models > 0
                  ? `, with ${models} ${models === 1 ? 'model' : 'models'}`
                  : ''}
                . Add another provider whenever you want.
              </>
            ) : (
              (failure?.note ??
              'Something stopped setup before a model connected.')
            )}
          </p>
        </div>
        <button
          type="button"
          aria-label="Dismiss setup notice"
          onClick={onDismiss}
          className="-mt-1 -mr-1 flex size-7 shrink-0 items-center justify-center rounded-full text-ink-faint transition-colors duration-150 hover:bg-surface-hover hover:text-ink focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          <X className="size-4" aria-hidden />
        </button>
      </header>

      {phase === 'running' && activity.length > 0 ? (
        <ol
          aria-label="Setup progress"
          className="flex flex-col gap-2 border-t border-popover-edge pt-3"
        >
          {activity.map((entry) => (
            <li key={entry.id} className="flex items-start gap-2.5">
              <LogGlyph status={entry.status} />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-ink">{entry.title}</span>
                {entry.status === 'running' && entry.note ? (
                  <span className="truncate text-xs leading-4 text-ink-faint">
                    {entry.note}{' '}
                    <span className="tabular-nums">
                      ({seconds(now, entry.noteAt ?? entry.startedAt)})
                    </span>
                  </span>
                ) : entry.status === 'skipped' && entry.note ? (
                  <span className="truncate text-xs leading-4 text-ink-faint">
                    {entry.note}
                  </span>
                ) : null}
              </span>
            </li>
          ))}
        </ol>
      ) : null}

      {phase === 'running' && running && slow(running, now) ? (
        <div className="flex items-center gap-3 border-t border-popover-edge pt-3">
          <span className="min-w-0 flex-1 text-pretty text-ink-faint">
            Taking longer than usual. It can finish in the background.
          </span>
          <Button variant="outline" size="sm" onClick={onSkipStep}>
            Skip for now
          </Button>
        </div>
      ) : null}

      {phase === 'done' ? (
        <ul className="flex flex-col gap-2 border-t border-popover-edge pt-3">
          <Fact icon={<Scale className="size-4" aria-hidden />}>
            {judge.kind === 'answering' ? (
              <>
                {judge.title} is your decision model
                {judge.via ? `, through your ${judge.via} sign-in` : ''}.
              </>
            ) : judge.kind === 'failed' ? (
              <>
                {judge.title} could not be set up as your decision model:{' '}
                {judge.error}
              </>
            ) : (
              'No decision model yet. Add one from the decision model control in the composer.'
            )}
          </Fact>
        </ul>
      ) : null}

      {tour.kind === 'failed' ? (
        <p role="alert" className="text-pretty text-ink-faint">
          The tour could not open: {tour.error}
        </p>
      ) : null}

      {phase === 'done' ? (
        <footer className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            onClick={onTour}
            disabled={tour.kind === 'preparing'}
          >
            {tour.kind === 'preparing' ? (
              <LoaderCircle
                className="animate-spin motion-reduce:animate-none"
                aria-hidden
              />
            ) : null}
            {tour.kind === 'preparing' ? 'Opening the tour' : 'Take the tour'}
          </Button>
          <Button variant="outline" size="sm" onClick={onAddProvider}>
            Add provider
          </Button>
        </footer>
      ) : phase === 'failed' ? (
        <footer className="flex flex-wrap items-center gap-2">
          <Button size="sm" onClick={onOpenSetup}>
            Open setup
          </Button>
        </footer>
      ) : null}
    </section>
  )
}

/** A step past `SLOW_STEP_MS` offers "Skip for now", as the wizard does. */
function slow(entry: ActivityEntry, now: number): boolean {
  return entry.startedAt !== undefined && now - entry.startedAt >= SLOW_STEP_MS
}

/** One quiet line about what setup left: a glyph in the 16px column, then the words. */
function Fact({
  icon,
  children,
}: {
  icon: React.ReactNode
  children: React.ReactNode
}) {
  return (
    <li className="flex items-start gap-2.5 text-pretty text-ink-faint">
      <span className="flex h-5 w-4 shrink-0 items-center justify-center text-ink-faint">
        {icon}
      </span>
      <span className="min-w-0 flex-1">{children}</span>
    </li>
  )
}
