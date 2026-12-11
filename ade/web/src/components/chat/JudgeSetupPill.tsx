import { LoaderCircle, Plus, RefreshCw, Scale } from '@iii-workers/icons'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@/components/shadcn/empty'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { judgeMark } from '@/lib/judge-marks'
import {
  installedWorkerNames,
  readableError,
  readConsoleConfig,
  readProviderStates,
  runStep,
} from '@/lib/onboarding/api'
import { JUDGE_OPTIONS, type JudgeOption } from '@/lib/onboarding/catalog'
import {
  judgePlan,
  judgeViaReady,
  type PlanStep,
  type ProviderState,
} from '@/lib/onboarding/plan'
import { ProviderIcon } from './ProviderIcon'

/** The id the judge worker's UI registers its composer picker under. */
export const JUDGE_CONTROL_ID = 'judge-provider'

type AddState =
  | { kind: 'idle' }
  /** `note`: what the add waits on, as Compose reports it. */
  | { kind: 'adding'; judge: string; note?: string }
  | { kind: 'failed'; judge: string; error: string }

// One add for the whole console: every composer's pill shows the same run,
// and a second click (another pane) never starts a second `compose::add`.
let state: AddState = { kind: 'idle' }
const listeners = new Set<() => void>()
/** Whether a run started here has not come back yet. */
let inFlight = false
/** How long an added judge gets to show its picker before the pill offers again. */
const PICKER_WAIT_MS = 20_000

function setState(next: AddState) {
  state = next
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    // The hub's picker took the pill's place: a pill that comes back later
    // (the hub removed again) starts over.
    if (listeners.size === 0 && !inFlight) state = { kind: 'idle' }
  }
}

/** For tests: back to the pill nobody clicked. */
export function resetJudgeSetup() {
  inFlight = false
  setState({ kind: 'idle' })
}

/**
 * What adding `option` runs: the hub and that judge, and the hub answering
 * with it (through the Codex sign-in when `via`). The hub declares Jev as
 * its dependency, so compose brings that in too and keeps it; the picker
 * leaves it out of the list until someone gives it a key.
 */
export function addJudgeSteps(
  option: JudgeOption,
  via: boolean,
  installed: ReadonlySet<string>,
): PlanStep[] {
  return (
    judgePlan([{ option, ...(via ? { via: true } : {}) }], installed)
      // The answer check waits for a local judge's model download; the hub's
      // picker shows that wait itself, so the add does not block on it.
      .filter((step) => step.kind !== 'check-judge')
  )
}

/** Add the hub with the decision model the person chose. */
async function addJudge(option: JudgeOption, via: boolean) {
  if (state.kind === 'adding') return
  inFlight = true
  setState({ kind: 'adding', judge: option.id })
  try {
    const [installed, consoleConfig] = await Promise.all([
      installedWorkerNames(),
      readConsoleConfig(),
    ])
    const report = ({ note }: { note?: string }) => {
      if (state.kind === 'adding') setState({ ...state, note })
    }
    for (const step of addJudgeSteps(option, via, installed)) {
      await runStep(step, {
        consoleConfig,
        report,
        signal: { cancelled: false },
      })
    }
    inFlight = false
    if (listeners.size === 0) {
      state = { kind: 'idle' }
      return
    }
    // Its picker replaces the pill; until it does, the pill keeps saying so.
    const loading: AddState = {
      kind: 'adding',
      judge: option.id,
      note: 'Loading the decision model picker',
    }
    setState(loading)
    setTimeout(() => {
      if (state === loading) setState({ kind: 'idle' })
    }, PICKER_WAIT_MS)
  } catch (error) {
    inFlight = false
    setState({ kind: 'failed', judge: option.id, error: readableError(error) })
  }
}

/**
 * The composer's Judge row while no judge is installed: the judge worker's
 * own picker only appears once its hub runs, so without this a new user has
 * no way to find a judge. It says so ("Add a judge"); a click opens a
 * popover with the empty state and the judges to choose from. Nothing is
 * installed until one is chosen, and only that one is. With Codex signed
 * in, Decisions leads and needs no key.
 */
export function JudgeSetupPill({ disabled }: { disabled?: boolean }) {
  const current = useSyncExternalStore(subscribe, () => state)
  const [open, setOpen] = useState(false)
  const [providers, setProviders] = useState<ProviderState[] | null>(null)
  useEffect(() => {
    if (!open) return
    let cancelled = false
    void readProviderStates()
      .then((next) => {
        if (!cancelled) setProviders(next)
      })
      .catch(() => {
        if (!cancelled) setProviders([])
      })
    return () => {
      cancelled = true
    }
  }, [open])
  const adding = current.kind === 'adding'
  const failed = current.kind === 'failed'
  const through = (option: JudgeOption) => judgeViaReady(option, providers)
  // The one that needs nothing typed leads; the rest keep the catalog order.
  const options = [...JUDGE_OPTIONS].sort(
    (a, b) => Number(through(b)) - Number(through(a)),
  )
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        disabled={disabled}
        aria-label={
          adding
            ? 'Decision model: adding'
            : failed
              ? 'Decision model: not added'
              : 'Add a decision model'
        }
        title={
          adding
            ? 'Adding the decision model'
            : 'No decision model yet. Add one'
        }
        render={<ComposerPill />}
      >
        {adding ? (
          <LoaderCircle
            aria-hidden
            className="size-4 shrink-0 animate-spin motion-reduce:animate-none"
          />
        ) : (
          <Scale aria-hidden className="size-4 shrink-0" />
        )}
        {failed ? (
          <span
            aria-hidden
            className="size-1.5 shrink-0 rounded-full bg-warn"
          />
        ) : null}
        {/* Folds to the glyph in a tight composer row (`.composer-fold`). */}
        <span className="composer-fold-label truncate">
          {adding ? 'Adding decision model' : 'Add a decision model'}
        </span>
      </PopoverTrigger>
      <PopoverContent side="top" align="start" className="w-96">
        <Empty>
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <Scale aria-hidden className="size-4" />
            </EmptyMedia>
            <EmptyTitle>No decision model yet</EmptyTitle>
            <EmptyDescription>
              A decision model is a small, fast model that answers the agent’s
              little decisions: which function to call, how to fix a broken
              call, what to click on a page. Choose one to add.
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
        <ul aria-label="Decision models to add" className="flex flex-col">
          {options.map((option) => {
            const busy = adding && current.judge === option.id
            const lost = failed && current.judge === option.id
            const viaCodex = through(option)
            return (
              <li
                key={option.id}
                className="flex items-start gap-3 rounded-lg px-2 py-2"
              >
                <ProviderIcon
                  iconSvg={judgeMark(option.id)}
                  providerId={`judge-${option.id}`}
                  label={option.title}
                />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm font-medium text-ink">
                    {option.title}
                  </span>
                  <span className="text-xs text-muted-foreground">
                    {viaCodex && option.via
                      ? `No key needed · uses ${option.via.plan}`
                      : option.runs}
                  </span>
                  {busy && current.note ? (
                    <span
                      role="status"
                      className="truncate text-xs text-muted-foreground"
                    >
                      {current.note}
                    </span>
                  ) : null}
                  {lost ? (
                    <span role="alert" className="text-xs text-alert">
                      {current.error}
                    </span>
                  ) : null}
                </span>
                <Button
                  size="sm"
                  variant={viaCodex ? 'default' : 'secondary'}
                  disabled={disabled || adding}
                  aria-label={`${lost ? 'Retry adding' : 'Add'} ${option.title}`}
                  onClick={() => void addJudge(option, viaCodex)}
                >
                  {busy ? (
                    <LoaderCircle
                      aria-hidden
                      className="animate-spin motion-reduce:animate-none"
                    />
                  ) : lost ? (
                    <RefreshCw aria-hidden />
                  ) : (
                    <Plus aria-hidden />
                  )}
                  {busy ? 'Adding' : lost ? 'Retry' : 'Add'}
                </Button>
              </li>
            )
          })}
        </ul>
      </PopoverContent>
    </Popover>
  )
}
