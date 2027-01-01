import { LoaderCircle, Plus, RefreshCw, Scale } from '@iii-workers/icons'
import {
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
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
  type KeyInput,
  type PlanStep,
  type ProviderState,
} from '@/lib/onboarding/plan'
import { ComposerPickerListContext } from './ComposerPickerRow'
import { ProviderIcon } from './ProviderIcon'

// viewport: phone chrome — the popover is a bottom sheet in the phone layout, with
// 44px actions and 13px second lines; see
// viewport-breakpoint-conformance.test.ts.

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
/** How long focus waits for the judge's picker to take the pill's place. */
const HANDOFF_WAIT_MS = 5_000
/** The judge worker's picker button, once its UI has taken the pill's place. */
const JUDGE_PICKER_TRIGGER = '[data-iii-ui="judge"] [aria-haspopup]'

/**
 * The pill gave way to the judge's own picker while it held focus (the add
 * it ran just finished): focus moves on to that picker's button in the same
 * composer, never to the top of the page. Base UI may first return focus
 * from the closing popover to whatever was focused before it; that is
 * overridden too, but nothing the person moved to since.
 */
function handFocusToPicker(composer: Element) {
  const started = performance.now()
  let settled: Element | null | undefined
  const step = () => {
    if (!composer.isConnected) return
    const active = document.activeElement
    // The first frame records where the closing popover put focus.
    if (settled === undefined) settled = active
    else if (active !== settled && active !== document.body && active !== null)
      return
    const picker = composer.querySelector<HTMLElement>(JUDGE_PICKER_TRIGGER)
    if (picker) {
      picker.focus({ preventScroll: true })
      return
    }
    if (performance.now() - started < HANDOFF_WAIT_MS)
      requestAnimationFrame(step)
  }
  requestAnimationFrame(step)
}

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
  key?: KeyInput,
): PlanStep[] {
  return (
    judgePlan(
      [{ option, ...(via ? { via: true } : key ? { key } : {}) }],
      installed,
    )
      // The answer check waits for a local judge's model download; the hub's
      // picker shows that wait itself, so the add does not block on it.
      .filter((step) => step.kind !== 'check-judge')
  )
}

/** Add the hub with the decision model the person chose (and its key, for a hosted one). */
async function addJudge(option: JudgeOption, via: boolean, key?: KeyInput) {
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
    for (const step of addJudgeSteps(option, via, installed, key)) {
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
  // The hosted decision model whose key is being typed, before it is added:
  // its settings are the step after the add, so they come first, here.
  const [keying, setKeying] = useState<string | null>(null)
  const [keyValue, setKeyValue] = useState('')
  const keyFieldRef = useRef<HTMLInputElement>(null)
  const keyId = useId()
  const triggerRef = useRef<HTMLButtonElement>(null)
  const popupRef = useRef<HTMLDivElement>(null)
  // The judge's picker takes this pill's place once an add lands. Holding
  // focus then (the popover's Add, or the pill itself), the pill passes it
  // on to that picker. Read before React removes the pill's nodes.
  useLayoutEffect(
    () => () => {
      const trigger = triggerRef.current
      const active = document.activeElement
      if (!trigger || !active) return
      if (active !== trigger && !popupRef.current?.contains(active)) return
      const composer = trigger.closest('.composer-shell')
      if (composer) handFocusToPicker(composer)
    },
    [],
  )
  useEffect(() => {
    if (keying) keyFieldRef.current?.focus()
  }, [keying])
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
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  // In the settings sheet the row already says what it is.
  const named = useContext(ComposerPickerListContext)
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
        ref={triggerRef}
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
            className="size-1.5 shrink-0 rounded-full bg-attention"
          />
        ) : null}
        {/* Folds to the glyph in a tight composer row (`.composer-fold`). */}
        <span className="composer-fold-label truncate">
          {adding ? 'Adding' : 'Add'}
          {named ? null : adding ? ' decision model' : ' a decision model'}
        </span>
      </PopoverTrigger>
      <PopoverContent ref={popupRef} side="top" align="start" className="w-96">
        <div className="flex flex-col gap-1 px-2 pt-2 pb-3">
          <h2 className="text-base font-semibold leading-5.5 text-ink">
            No decision model yet
          </h2>
          <p className="text-pretty text-sm leading-5 text-ink-faint">
            A decision model is a small, fast model that answers the agent’s
            little decisions: which function to call, how to fix a broken call,
            what to click on a page. Choose one to add.
          </p>
        </div>
        <ul
          aria-label="Decision models to add"
          className="flex flex-col divide-y divide-edge"
        >
          {options.map((option) => {
            const busy = adding && current.judge === option.id
            const lost = failed && current.judge === option.id
            const viaCodex = through(option)
            // A hosted decision model answers only with its key: Add asks
            // for it first, and the add brings it in.
            const needsKey = option.envVar !== undefined && !viaCodex
            const asking = needsKey && keying === option.id
            const key = keyValue.trim()
            const add = () => {
              if (adding) return
              if (needsKey && !asking) {
                setKeyValue('')
                setKeying(option.id)
                return
              }
              if (asking && !key) {
                keyFieldRef.current?.focus()
                return
              }
              void addJudge(
                option,
                viaCodex,
                asking ? { mode: 'paste', value: key } : undefined,
              )
            }
            return (
              <li
                key={option.id}
                className="flex flex-wrap items-center gap-3 px-2 py-2.5"
              >
                <ProviderIcon
                  providerId={`judge-${option.id}`}
                  label={option.title}
                />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm font-medium text-ink max-sm:text-base">
                    {option.title}
                  </span>
                  <span className="text-xs text-ink-faint max-sm:text-body">
                    {viaCodex && option.via
                      ? `No key needed · uses ${option.via.plan}`
                      : option.runs}
                  </span>
                  {busy && current.note ? (
                    <span
                      role="status"
                      className="truncate text-xs text-ink-faint max-sm:text-body"
                    >
                      {current.note}
                    </span>
                  ) : null}
                  {lost ? (
                    <span
                      role="alert"
                      className="text-xs text-alert max-sm:text-body"
                    >
                      {current.error}
                    </span>
                  ) : null}
                </span>
                <Button
                  size={phone ? 'touch' : 'sm'}
                  variant={viaCodex || asking ? 'default' : 'secondary'}
                  // The add running keeps its button focusable (a disabled
                  // one would drop focus to the page): it only ignores clicks.
                  disabled={disabled || (adding && !busy)}
                  aria-disabled={busy || undefined}
                  aria-expanded={needsKey ? asking : undefined}
                  aria-controls={asking ? `${keyId}-${option.id}` : undefined}
                  aria-label={`${lost ? 'Retry adding' : 'Add'} ${option.title}`}
                  onClick={add}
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
                {asking ? (
                  <form
                    id={`${keyId}-${option.id}`}
                    noValidate
                    className="flex basis-full flex-col gap-1.5 sm:pl-9"
                    onSubmit={(event) => {
                      event.preventDefault()
                      add()
                    }}
                  >
                    <label
                      htmlFor={`${keyId}-${option.id}-field`}
                      className="text-xs text-ink-faint max-sm:text-body"
                    >
                      {option.keyOwner ?? option.title} API key
                    </label>
                    <Input
                      ref={keyFieldRef}
                      id={`${keyId}-${option.id}-field`}
                      type="password"
                      className="max-sm:h-11"
                      name={option.envVar}
                      value={keyValue}
                      // Read-only, never disabled, while it adds: focus stays.
                      readOnly={busy}
                      autoComplete="off"
                      spellCheck={false}
                      onChange={(event) =>
                        setKeyValue(event.currentTarget.value)
                      }
                    />
                    {option.keysUrl ? (
                      <a
                        href={option.keysUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="flex items-center self-start text-xs text-ink-faint underline underline-offset-2 hover:text-ink max-sm:min-h-11 max-sm:text-body"
                      >
                        Get a {option.keyOwner ?? option.title} key
                      </a>
                    ) : null}
                  </form>
                ) : null}
              </li>
            )
          })}
        </ul>
      </PopoverContent>
    </Popover>
  )
}
