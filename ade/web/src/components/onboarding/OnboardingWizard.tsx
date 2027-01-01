import { X } from '@iii-workers/icons'
import {
  domAnimation,
  LazyMotion,
  MotionConfig,
  m,
  useReducedMotion,
} from 'motion/react'
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { Button as SharedButton } from '@/components/shadcn/button'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/ui/Dialog'
import { IconButton } from '@/components/ui/IconButton'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { Wordmark } from '@/components/ui/Wordmark'
import { useVisualViewportFit } from '@/hooks/use-visual-viewport-fit'
import { type AgentEntry, listAgents } from '@/lib/backend/directory-prompts'
import { requestComposerFocus } from '@/lib/composer-insert'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchOnboardingState,
  type OnboardingStatus,
  readableError,
  saveOnboardingState,
} from '@/lib/onboarding/api'
import {
  type AutoSetup,
  autoConnectPlan,
  autoJudgePlan,
  readAutoSetup,
} from '@/lib/onboarding/auto'
import type { JudgeOption } from '@/lib/onboarding/catalog'
import {
  type KitInstall,
  onboardingKitsSnapshot,
  retryOnboardingKit,
  startOnboardingKits,
  subscribeOnboardingKits,
} from '@/lib/onboarding/kits'
import {
  browserIsAutomated,
  onOnboardingWizardRequest,
  shouldAutoOpenOnboarding,
  type WizardStepId,
} from '@/lib/onboarding/open'
import { servesUsableModels } from '@/lib/onboarding/plan'
import {
  type ExamplePrompt,
  fetchExamplePrompts,
} from '@/lib/onboarding/prompts'
import {
  type FinishChoice,
  finishStep,
  reportSetupStep,
  type SetupStepId,
  type SetupStepProperties,
  type TourEntry,
} from '@/lib/onboarding/telemetry'
import { openTour, prepareTour } from '@/lib/onboarding/tour'
import { setupCompleted } from '@/lib/telemetry'
import { BrowserStep } from './BrowserStep'
import { ExploreStep, type TourState } from './ExploreStep'
import { startExamplePrompt } from './example-prompt'
import { JudgeStep } from './JudgeStep'
import { ModelsStep } from './ModelsStep'
import type { StepPosition } from './parts'
import {
  type AutoSetupPhase,
  type JudgeOutcome,
  SetupNotice,
} from './SetupNotice'
import { Stepper, type StepperStep } from './Stepper'
import { type SetupBack, SetupBackContext } from './setup-back'
import {
  connectedModelCount,
  type MachineSnapshot,
  useOnboarding,
} from './use-onboarding'
import { WelcomeStep } from './WelcomeStep'

// viewport: phone chrome — in the phone layout setup is a screen of its own, and its
// notices sit under the chat's header; see
// viewport-breakpoint-conformance.test.ts.

const STEPS: readonly StepperStep[] = [
  { id: 'welcome', title: 'Welcome', description: 'What the ADE does' },
  // The id stays `models`: it is the step id setup's usage events carry.
  { id: 'models', title: 'Providers', description: 'Connect a provider' },
  // Listed only while it has something to do (see `showBrowser`).
  {
    id: 'browser',
    title: 'Browser',
    description: 'Chromium for agents',
    optional: true,
  },
  {
    id: 'judge',
    title: 'Decision model',
    description: 'Small decision models',
    optional: true,
  },
  { id: 'explore', title: 'Explore iii', description: 'Where to start' },
]

/** "Step N of M" counts the steps that set something up. */
export function stepPosition(
  steps: readonly { id: WizardStepId }[],
  id: WizardStepId,
): StepPosition | undefined {
  const setup = steps.filter(
    (entry) => entry.id !== 'welcome' && entry.id !== 'explore',
  )
  const index = setup.findIndex((entry) => entry.id === id)
  return index < 0 ? undefined : { index: index + 1, total: setup.length }
}

/**
 * First-run setup. Mounted once in `App`. It opens by itself the first time
 * a person loads this machine's ADE (`ade::onboarding::get` reports `new`
 * and does not turn auto-open off; never in a browser under automation — see
 * `shouldAutoOpenOnboarding`), and whenever something calls
 * `requestOnboardingWizard` — the chat's "configure a provider" call to
 * action, or the command palette.
 *
 * Two steps: Welcome, then Models, where what this machine already has
 * (a signed-in coding agent, a key) starts ticked. Next connects it and
 * lands the person in the chat; nothing else is asked. With Codex signed
 * in, the judge answers through it (Decisions, `auth: codex`), set up
 * behind the corner notice (`landOnChat`, `SetupNotice`); without, the
 * composer's Judge control says to add one.
 *
 * Finishing records `completed` and skipping records `dismissed`, beside the
 * workspace layout in the ADE's data directory, so it never reopens on its
 * own after either.
 *
 * Explore iii, after the last setup step, offers three ways in: the example
 * prompts the project's template declares (`onboarding.yaml`, read through
 * `ade::onboarding::prompts`; a click opens a new chat that sends the
 * prompt, its agent profile and model chosen — see `openExamplePrompt`), the
 * learn-iii tour (its worker added when it is not running yet), or closing
 * setup to explore alone.
 */
export function OnboardingWizardHost() {
  const reduceMotion = useReducedMotion()
  const ctx = useConversationsCtxOptional()
  const live = ctx?.backend.id === 'real'
  const [open, setOpen] = useState(false)
  const [step, setStep] = useState<WizardStepId>('welcome')
  const [visited, setVisited] = useState<ReadonlySet<WizardStepId>>(
    () => new Set(['welcome']),
  )
  const [prompts, setPrompts] = useState<ExamplePrompt[] | null>(null)
  const [agents, setAgents] = useState<AgentEntry[] | null>(null)
  const ctxRef = useRef(ctx)
  const popupRef = useRef<HTMLDivElement>(null)
  ctxRef.current = ctx
  const [tour, setTour] = useState<TourState>({ kind: 'idle' })
  /** The judge strategies the Judge step left answering, default first. */
  const [judges, setJudges] = useState<JudgeOption[]>([])
  // The template's kits install in the background from the moment the
  // wizard first opens; the run outlives the dialog (this host stays
  // mounted), so skipping or closing setup does not stop it.
  const kits = useSyncExternalStore(
    subscribeOnboardingKits,
    onboardingKitsSnapshot,
  )
  useEffect(() => {
    if (open && live) void startOnboardingKits()
  }, [open, live])
  // Failed-kit notices dismissed after setup closed; a retry shows it again.
  const [hiddenKits, setHiddenKits] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  const status = useRef<OnboardingStatus | null>(null)
  const refreshModels = ctx?.refreshModels
  // Setup that asks nothing: `null` until a first run starts it, and again
  // once its notice is dismissed or the wizard takes over.
  const [auto, setAuto] = useState<{
    phase: AutoSetupPhase
    setup: AutoSetup | null
    judge: JudgeOutcome
  } | null>(null)
  const autoStarted = useRef(false)
  // Kept reading while the setup notice still follows a run.
  const onboarding = useOnboarding(open || auto !== null, () => {
    // The composer's picker follows router events, but a provider that
    // registers between two of them would otherwise wait for the next one.
    void refreshModels?.()
  })
  const busy = onboarding.running !== null || tour.kind === 'preparing'
  // The Browser step joins the list when the project runs the browser worker
  // and the machine has no Chromium for it (or someone asks for it), and
  // stays listed once shown.
  // Connecting a model is the whole of setup: it ends in the chat. Browser,
  // Judge and Explore are listed only when something opened them (the
  // Chromium notice, a settings link), and then stay listed.
  const [browserListed, setBrowserListed] = useState(false)
  const [judgeListed, setJudgeListed] = useState(false)
  const showBrowser = browserListed || step === 'browser'
  const showJudge = judgeListed || step === 'judge' || step === 'explore'
  const steps = STEPS.filter(
    (entry) =>
      (entry.id !== 'browser' || showBrowser) &&
      ((entry.id !== 'judge' && entry.id !== 'explore') || showJudge),
  )

  useEffect(() => {
    if (!live) return
    let cancelled = false
    void fetchOnboardingState()
      .then(async (state) => {
        if (cancelled || !state) return
        status.current = state.status
        // Someone who has been through setup on this machine gets the
        // template's kits checked on every load, wizard open or not, so a
        // kit that failed before is retried after a reload. A first run
        // waits for the wizard, as before.
        if (state.status === 'completed' || state.status === 'dismissed') {
          void startOnboardingKits()
        }
        // Someone who finished setup may jump straight to any part of it.
        if (state.status === 'completed') {
          setVisited(new Set(STEPS.map((entry) => entry.id)))
        }
        // First run opens whatever the router serves; after setup, only a
        // project with no model connected opens it again.
        const models =
          state.status === 'new'
            ? null
            : await connectedModelCount().catch(() => null)
        if (
          !cancelled &&
          shouldAutoOpenOnboarding(state, browserIsAutomated(), models)
        ) {
          // Same default as a manual reopen: past the welcome once setup
          // has been finished.
          if (state.status === 'completed') setStep('models')
          setOpen(true)
        }
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [live])

  // The first scan decides: something to connect with nothing typed runs
  // now, in the background; nothing found (or a scan that failed) is what
  // the wizard is for.
  const record = useCallback((next: OnboardingStatus, summary?: unknown) => {
    // Never demote a finished setup to dismissed by closing it again.
    if (next === 'dismissed' && status.current === 'completed') return
    status.current = next
    void saveOnboardingState(next, summary).catch(() => undefined)
  }, [])
  const onboardingRef = useRef(onboarding)
  onboardingRef.current = onboarding
  /**
   * Setup that asks nothing, behind the corner notice: connect what
   * `setup` found, wire the judge that follows from what serves models
   * then (Decisions through a Codex sign-in, with no judge step), record
   * setup as finished, and leave the person in the chat.
   */
  const runAuto = useCallback(
    async (setup: AutoSetup, snapshot: MachineSnapshot) => {
      // Only a connect is worth watching; the decision model that follows
      // (Codex) is wired quietly behind a notice that already says done.
      const connecting = autoConnectPlan(setup, snapshot).length > 0
      setAuto({
        phase: connecting ? 'running' : 'done',
        setup,
        judge: { kind: 'none' },
      })
      const controller = onboardingRef.current
      void startOnboardingKits()
      const connect = autoConnectPlan(setup, snapshot)
      if (connect.length > 0 && !(await controller.run('models', connect))) {
        setAuto({ phase: 'failed', setup, judge: { kind: 'none' } })
        return
      }
      // The judge follows from what serves models now, not from the scan
      // taken before anything was added.
      let judge: JudgeOutcome = setup.judgeAnswering
        ? { kind: 'answering', title: setup.judgeAnswering.title }
        : { kind: 'none' }
      const judgeSteps = autoJudgePlan(setup, onboardingRef.current.latest())
      if (setup.judge && judgeSteps.length > 0) {
        const { option, via } = setup.judge
        const answered = await onboardingRef.current.run('judge', judgeSteps)
        judge = answered
          ? {
              kind: 'answering',
              title: option.title,
              via: via ? option.via?.title : undefined,
            }
          : {
              kind: 'failed',
              title: option.title,
              error:
                'it did not answer. Add a decision model from the composer.',
            }
      }
      const after = onboardingRef.current.latest()
      const providers = (after.providers ?? [])
        .filter(servesUsableModels)
        .map((provider) => ({
          id: provider.id,
          models: provider.modelCount,
          credential_ref: provider.credentialRef,
        }))
      setupCompleted()
      record('completed', {
        auto: true,
        providers,
        judge:
          judge.kind === 'answering'
            ? (setup.judge?.option.id ?? setup.judgeAnswering?.id ?? null)
            : null,
        judges:
          judge.kind === 'answering'
            ? [setup.judge?.option.id ?? setup.judgeAnswering?.id].filter(
                (id): id is string => typeof id === 'string',
              )
            : [],
        // Everything setup added: here, and in the Models step before it.
        workers_added: [
          ...new Set([
            ...onboardingRef.current.activity
              .filter((entry) => entry.status === 'done')
              .flatMap((entry) => entry.workers ?? []),
            ...[...connect, ...judgeSteps].flatMap((planStep) =>
              planStep.kind === 'add-workers' ? planStep.workers : [],
            ),
          ]),
        ],
        chromium_installed: false,
      })
      setVisited(new Set(STEPS.map((entry) => entry.id)))
      if (live) {
        reportSetupStep('finish', 1, {
          outcome: 'auto',
          substep_id: 'auto',
          step_title: 'Set up without questions',
          providers: providers.map((provider) => provider.id),
          provider_count: providers.length,
          judges:
            judge.kind === 'answering' && setup.judge
              ? [setup.judge.option.id]
              : [],
        })
      }
      setAuto({ phase: 'done', setup, judge })
    },
    [record, live],
  )

  useEffect(
    () =>
      onOnboardingWizardRequest((target) => {
        // Someone who finished setup has read the welcome: reopening goes
        // straight to Models.
        const next =
          target ?? (status.current === 'completed' ? 'models' : 'welcome')
        if (next === 'browser') setBrowserListed(true)
        if (next === 'judge' || next === 'explore') setJudgeListed(true)
        setStep(next)
        setVisited((current) => new Set([...current, next]))
        setOpen(true)
      }),
    [],
  )

  // Usage: one announcement per step the person moves on from, read after
  // the move renders so it sees what the step's install just changed (see
  // `reportSetupStep`; nothing typed is reported).
  const stepIds = steps.map((entry) => entry.id).join(',')
  const stepStartedAt = useRef(Date.now())
  const report = useCallback(
    (id: SetupStepId, properties: SetupStepProperties = {}) => {
      if (!live) return
      // Numbered like a tour step: its place in the list setup showed.
      // Finish comes after the last step; Closed takes the step it left.
      const order = stepIds.split(',')
      const at = id === 'closed' ? String(properties.at_step) : id
      const index = order.indexOf(at)
      reportSetupStep(id, index < 0 ? order.length + 1 : index + 1, {
        ...properties,
        step_ms: Date.now() - stepStartedAt.current,
        skipped_jobs: onboarding.activity.filter(
          (entry) => entry.status === 'skipped',
        ).length,
      })
    },
    [live, stepIds, onboarding.activity],
  )
  const reportRef = useRef(report)
  reportRef.current = report
  const outcomeRef = useRef<(id: WizardStepId) => SetupStepProperties>(
    () => ({}),
  )
  outcomeRef.current = (id): SetupStepProperties => {
    const { activity, snapshot } = onboarding
    const did = (group: string, status: string) =>
      activity.some((entry) => entry.group === group && entry.status === status)
    const providers = (snapshot.providers ?? [])
      .filter(servesUsableModels)
      .map((provider) => provider.id)
    switch (id) {
      case 'welcome':
        return { outcome: 'started' }
      case 'models':
        return {
          outcome: did('models', 'done')
            ? 'connected'
            : providers.length > 0
              ? 'continued'
              : 'skipped',
          providers,
          provider_count: providers.length,
        }
      case 'browser':
        return {
          outcome: did('browser', 'done')
            ? 'installed'
            : did('browser', 'skipped')
              ? 'download_skipped'
              : snapshot.browser?.found
                ? 'already_installed'
                : 'skipped',
        }
      case 'judge':
        return {
          outcome: did('judge', 'done')
            ? 'set_up'
            : judges.length > 0
              ? 'continued'
              : 'skipped',
          judges: judges.map((option) => option.id),
        }
      default:
        return {}
    }
  }
  const lastStep = useRef<WizardStepId>(step)
  useEffect(() => {
    const previous = lastStep.current
    lastStep.current = step
    const order = stepIds.split(',')
    if (previous !== step && order.indexOf(step) > order.indexOf(previous)) {
      reportRef.current(previous as SetupStepId, outcomeRef.current(previous))
    }
    stepStartedAt.current = Date.now()
  }, [step, stepIds])

  const go = useCallback((next: WizardStepId) => {
    if (next === 'browser') setBrowserListed(true)
    if (next === 'judge' || next === 'explore') setJudgeListed(true)
    setStep(next)
    setVisited((current) => new Set([...current, next]))
  }, [])

  // Closable at any point, a running step included: the run carries on
  // without the dialog (see `useOnboarding`).
  const close = useCallback(() => {
    setOpen(false)
    if (step === 'explore') return
    report('closed', { at_step: step })
    record('dismissed')
  }, [record, report, step])

  // The last setup step hands over to Explore iii, and setup is recorded as
  // finished there.
  const finishSetup = useCallback(() => {
    go('explore')
    const providers = (onboarding.snapshot.providers ?? [])
      .filter(servesUsableModels)
      .map((provider) => ({
        id: provider.id,
        models: provider.modelCount,
        credential_ref: provider.credentialRef,
      }))
    const workers = [
      ...new Set(
        onboarding.activity
          .filter((entry) => entry.status === 'done')
          .flatMap((entry) => entry.workers ?? []),
      ),
    ]
    const chromiumInstalled = onboarding.activity.some(
      (entry) => entry.group === 'browser' && entry.status === 'done',
    )
    setupCompleted()
    record('completed', {
      providers,
      judge: judges[0]?.id ?? null,
      judges: judges.map((option) => option.id),
      workers_added: workers,
      kits: kits.map(({ kit, state }) => ({ kit, state })),
      chromium_installed: chromiumInstalled
        ? (onboarding.snapshot.browser?.version ?? true)
        : false,
    })
  }, [
    go,
    judges,
    kits,
    onboarding.activity,
    onboarding.snapshot.browser,
    onboarding.snapshot.providers,
    record,
  ])

  const retryKit = useCallback((kit: string) => {
    setHiddenKits((current) => {
      const next = new Set(current)
      next.delete(kit)
      return next
    })
    void retryOnboardingKit(kit)
  }, [])

  // Each time the dialog closes a new visit starts. A run that outlives the
  // visit it started in (a Connect or a Chromium download left running
  // after Close) must not move, or finish, a later one.
  const [visit, setVisit] = useState(0)
  useEffect(() => {
    if (!open) setVisit((current) => current + 1)
  }, [open])

  /**
   * A provider serves models: setup is over and the person lands in the
   * chat. Nothing more is asked. With Codex signed in, the judge answers
   * through it (judge-openai, `auth: codex`), set up behind the notice,
   * never a Judge step; anything else they add later from the composer.
   * With nothing connected ("Skip for now") the wizard just closes.
   */
  const landOnChat = useCallback(() => {
    const snapshot = onboardingRef.current.latest()
    const serving = (snapshot.providers ?? []).some(servesUsableModels)
    report('models', outcomeRef.current('models'))
    setOpen(false)
    window.requestAnimationFrame(requestComposerFocus)
    if (!serving) {
      record('dismissed')
      return
    }
    autoStarted.current = true
    // What the person chose in the Models step stands: nothing they left
    // unticked is connected behind their back.
    void runAuto({ ...readAutoSetup(snapshot), connect: [] }, snapshot)
  }, [record, report, runAuto])

  // Models and Browser ask to move on when their run returns, from a
  // callback made before the run started. The move happens here instead,
  // after that run's results have rendered, so the next step and the saved
  // summary come from the settled state rather than the stale callback.
  const [advance, setAdvance] = useState<{
    from: WizardStepId
    visit: number
  } | null>(null)
  const requestAdvance = useCallback(
    (from: WizardStepId, at: number) => setAdvance({ from, visit: at }),
    [],
  )
  useEffect(() => {
    if (!advance) return
    setAdvance(null)
    if (!open || advance.visit !== visit || step !== advance.from) return
    if (advance.from === 'models') landOnChat()
    else if (advance.from === 'browser') go('judge')
    else finishSetup()
  }, [advance, open, visit, step, go, finishSetup, landOnChat])

  const start = useCallback(
    (choice: FinishChoice) => {
      report('finish', finishStep(choice))
      setOpen(false)
      window.requestAnimationFrame(requestComposerFocus)
    },
    [report],
  )

  // Explore reads the project's example prompts, and the agent profiles they
  // name, each time it shows: the project's file may have changed since.
  useEffect(() => {
    if (!open || step !== 'explore') return
    if (!live) {
      setPrompts([])
      return
    }
    let cancelled = false
    setPrompts(null)
    void fetchExamplePrompts()
      .catch(() => [])
      .then((next) => {
        if (!cancelled) setPrompts(next)
      })
    void getIiiClient()
      .then(listAgents)
      .catch(() => null)
      .then((next) => {
        if (!cancelled && next) setAgents(next)
      })
    return () => {
      cancelled = true
    }
  }, [open, step, live])

  // One example per visit: a second click while the dialog animates out
  // would start (and send) a second chat.
  const starting = useRef(false)
  useEffect(() => {
    if (open) starting.current = false
  }, [open])

  /** Close setup and open a new chat that sends the prompt. */
  const startPrompt = useCallback(
    async (prompt: ExamplePrompt) => {
      if (starting.current) return
      starting.current = true
      reportRef.current(
        'finish',
        finishStep({ kind: 'example', title: prompt.title }),
      )
      setOpen(false)
      const api = ctxRef.current
      if (!api) return
      await startExamplePrompt(api, prompt, agents)
      window.requestAnimationFrame(requestComposerFocus)
    },
    [agents],
  )

  const startTour = useCallback(async (entry: TourEntry) => {
    setTour({ kind: 'preparing' })
    try {
      // Adding the tour's worker changes the project: the step says which
      // worker, and how far the add has got, while it runs.
      await prepareTour((progress) =>
        setTour({ kind: 'preparing', ...progress }),
      )
    } catch (error) {
      setTour({ kind: 'failed', error: readableError(error) })
      return false
    }
    setTour({ kind: 'idle' })
    // Its own step: `finish` is reported once per run, and a tour started
    // from the notice comes after setup already finished.
    reportRef.current('tour_started', { entry })
    reportRef.current('finish', finishStep({ kind: 'tour' }))
    setOpen(false)
    openTour()
    return true
  }, [])

  /** From the setup notice into the wizard, at `target`. */
  const openFromNotice = useCallback(
    (target: WizardStepId) => {
      setAuto(null)
      go(target)
      setOpen(true)
    },
    [go],
  )

  const content = useRef<HTMLDivElement>(null)
  const [back, setBack] = useState<SetupBack | null>(null)
  const stepNumber = steps.findIndex(({ id }) => id === step) + 1
  // A new step moves the caret to its primary action, so the keyboard path
  // through setup is Enter, Enter, Enter.
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-runs on purpose when the step changes; the DOM it reads is the new step's
  useEffect(() => {
    if (!open) return
    const frame = window.requestAnimationFrame(() =>
      primaryAction(content.current)?.focus(),
    )
    return () => window.cancelAnimationFrame(frame)
  }, [open, step])

  // Enter with the focus on nothing in particular (the body, the dialog,
  // plain text) takes the step's primary action. A button that had the focus
  // and was then disabled or removed (Connect while it runs) leaves the focus
  // there, and Enter must still move setup on. Controls keep their own Enter.
  useEffect(() => {
    if (!open) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== 'Enter' ||
        event.defaultPrevented ||
        event.isComposing ||
        event.altKey ||
        event.ctrlKey ||
        event.metaKey ||
        event.shiftKey
      ) {
        return
      }
      const target = event.target instanceof Element ? event.target : null
      const popup = popupRef.current
      if (!popup) return
      if (target && target !== document.body && !popup.contains(target)) return
      if (
        target?.closest(
          'input, textarea, select, button, a[href], [role="radio"], [role="checkbox"], [role="option"], [contenteditable="true"]',
        )
      ) {
        return
      }
      // The step's real primary button is the last one in its footer. While
      // it is disabled (Check again while a check runs), Enter does nothing:
      // it must never fall back to Skip or Back.
      const buttons =
        content.current?.querySelectorAll<HTMLButtonElement>('footer button')
      const primary = buttons?.[buttons.length - 1]
      if (!primary || primary.disabled) return
      event.preventDefault()
      primary.click()
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [open])

  // Finished steps stay a click away throughout, Explore iii included: setup
  // is recorded on reaching Explore, and going back after that only
  // re-records it on the way forward.
  const reachable = new Set<WizardStepId>(busy ? [] : visited)

  return (
    <LazyMotion features={domAnimation} strict>
      <MotionConfig reducedMotion="user">
        <Dialog
          open={open}
          onOpenChange={(next) => {
            if (!next) close()
          }}
          // Setup is a commitment: a click on the backdrop does not dismiss it.
          disablePointerDismissal
        >
          <DialogContent
            className="@container flex h-[min(660px,calc(100dvh-32px))] max-h-none w-[min(1260px,calc(100vw-32px))] max-w-none flex-row overflow-hidden p-0 max-sm:m-0 max-sm:h-full max-sm:w-full max-sm:rounded-none max-sm:bg-background max-sm:ring-0"
            showCloseButton={false}
            ref={popupRef}
            // Land on the step's primary action, not the first button in it.
            initialFocus={() => primaryAction(popupRef.current)}
          >
            <DialogTitle className="sr-only">Set up the harness</DialogTitle>
            <DialogDescription className="sr-only">
              Connect a model provider and see what the harness can do.
            </DialogDescription>
            <FitToViewport popup={popupRef} />
            <aside className="hidden w-50 shrink-0 flex-col border-r border-edge bg-card px-5 pt-5 pb-5 @lg:flex">
              <div
                aria-hidden
                className="flex h-6 items-center gap-2 text-body font-medium leading-none text-ink"
              >
                <Wordmark className="size-4" />
                Set up the harness
              </div>
              <Stepper
                steps={steps}
                current={step}
                reachable={reachable}
                onSelect={go}
                className="mt-7"
              />
            </aside>
            <div ref={content} className="flex min-w-0 flex-1 flex-col">
              {/* The close button's own strip: the body scrolls below it, never under it. */}
              <div className="hidden h-12 shrink-0 items-start justify-end px-4 pt-4 @lg:flex">
                <CloseButton />
              </div>
              {/* On a phone setup is a screen: one header, with the way back. */}
              <div className="shrink-0 @lg:hidden">
                <PhoneHeader
                  title="Set up the harness"
                  subtitle={`Step ${stepNumber} of ${steps.length} · ${steps[stepNumber - 1]?.title ?? ''}`}
                  onBack={back && !back.disabled ? back.go : undefined}
                  actions={<CloseButton size="icon-touch" />}
                />
              </div>
              <SetupBackContext.Provider value={setBack}>
                <m.div
                  key={step}
                  initial={reduceMotion ? false : { opacity: 0, y: 4 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{
                    duration: reduceMotion ? 0 : 0.16,
                    ease: [0.2, 0, 0, 1],
                  }}
                  className="flex min-h-0 flex-1 flex-col"
                >
                  {step === 'welcome' ? (
                    <WelcomeStep
                      onStart={() => go('models')}
                      onSkip={() => {
                        report('welcome', { outcome: 'skipped_setup' })
                        setOpen(false)
                        record('dismissed')
                      }}
                    />
                  ) : step === 'models' ? (
                    <ModelsStep
                      onboarding={onboarding}
                      onBack={() => go('welcome')}
                      onNext={() => requestAdvance('models', visit)}
                    />
                  ) : step === 'browser' ? (
                    <BrowserStep
                      onboarding={onboarding}
                      position={stepPosition(steps, 'browser')}
                      onBack={() => go('models')}
                      onNext={() => requestAdvance('browser', visit)}
                    />
                  ) : step === 'judge' ? (
                    <JudgeStep
                      onboarding={onboarding}
                      position={stepPosition(steps, 'judge')}
                      onBack={() => go(showBrowser ? 'browser' : 'models')}
                      onNext={(choices) => {
                        setJudges(choices)
                        requestAdvance('judge', visit)
                      }}
                    />
                  ) : (
                    <ExploreStep
                      connected={
                        (onboarding.snapshot.providers ?? []).filter(
                          servesUsableModels,
                        ).length > 0
                      }
                      prompts={prompts}
                      onPrompt={(prompt) => void startPrompt(prompt)}
                      tour={tour}
                      onTour={() => void startTour('explore')}
                      onOwn={() => start({ kind: 'own' })}
                      onFinish={() => start({ kind: 'finish' })}
                      onBack={() => go('judge')}
                      failedKits={kits.filter(
                        (install) => install.state === 'failed',
                      )}
                      onRetryKit={(kit) => retryKit(kit)}
                    />
                  )}
                </m.div>
              </SetupBackContext.Provider>
            </div>
          </DialogContent>
        </Dialog>
      </MotionConfig>
      {!open ? (
        // One corner for everything setup says once the dialog is away. On a
        // phone that corner is the composer's: it goes under the header.
        <div className="app-safe-top pointer-events-none fixed right-4 bottom-4 z-50 flex w-[min(400px,calc(100vw-32px))] flex-col gap-2 *:pointer-events-auto max-sm:inset-x-3 max-sm:top-17 max-sm:bottom-auto max-sm:w-auto">
          {auto ? (
            <SetupNotice
              phase={auto.phase}
              setup={auto.setup}
              snapshot={onboarding.snapshot}
              activity={onboarding.activity}
              tour={tour}
              onTour={() =>
                void startTour('notice').then((opened) => {
                  if (opened) setAuto(null)
                })
              }
              onAddProvider={() => openFromNotice('models')}
              onOpenSetup={() => openFromNotice('models')}
              onDismiss={() => setAuto(null)}
              onSkipStep={onboarding.skipStep}
            />
          ) : null}
          <FailedKitsNotice
            kits={kits.filter(
              (install) =>
                install.state === 'failed' && !hiddenKits.has(install.kit),
            )}
            onRetry={(kit) => retryKit(kit)}
            onDismiss={(kit) =>
              setHiddenKits((current) => new Set([...current, kit]))
            }
          />
        </div>
      ) : null}
    </LazyMotion>
  )
}

/**
 * Template kits whose install failed before the Directory saved a plan have
 * no row in Agents & Skills → Kits, so once setup is closed they would fail
 * silently. This stays in the corner until each is retried or dismissed;
 * a reload retries them anyway (see the host's kit effects).
 */
function FailedKitsNotice({
  kits,
  onRetry,
  onDismiss,
}: {
  kits: readonly KitInstall[]
  onRetry: (kit: string) => void
  onDismiss: (kit: string) => void
}) {
  if (kits.length === 0) return null
  return (
    <div
      role="status"
      aria-live="polite"
      className="flex w-full flex-col gap-2 rounded-xl border border-alert/30 bg-alert-muted px-3.5 py-3 font-sans text-sm leading-5 text-ink shadow-floating"
    >
      {kits.map((install) => (
        <div key={install.kit} className="flex items-start gap-3">
          <span className="min-w-0 flex-1 text-pretty">
            The {install.kit} kit could not be installed
            {install.message ? `: ${install.message}` : '.'}
          </span>
          <SharedButton
            variant="ghost"
            size="xs"
            onClick={() => onRetry(install.kit)}
          >
            Try again
          </SharedButton>
          <IconButton
            label={`Dismiss the ${install.kit} kit notice`}
            tooltip="Dismiss"
            size="xs"
            onClick={() => onDismiss(install.kit)}
          >
            <X className="size-4" aria-hidden />
          </IconButton>
        </div>
      ))}
    </div>
  )
}

function CloseButton({ size = 'icon' }: { size?: 'icon' | 'icon-touch' }) {
  return (
    <DialogClose
      aria-label="Close"
      render={<SharedButton variant="quiet" size={size} />}
    >
      <X className={size === 'icon' ? 'size-4' : 'size-5'} aria-hidden />
    </DialogClose>
  )
}

/**
 * On a phone setup follows the keyboard, so the key being pasted and the
 * button that uses it stay on screen. Mounted inside the popup: its ref is
 * set when the hook reads it.
 */
function FitToViewport({ popup }: { popup: RefObject<HTMLElement | null> }) {
  useVisualViewportFit(popup)
  return null
}

/** The step footer's primary action (the last enabled footer button). */
function primaryAction(root: HTMLElement | null): HTMLElement | null {
  if (!root) return null
  const buttons = root.querySelectorAll<HTMLButtonElement>(
    'footer button:not([disabled])',
  )
  return buttons[buttons.length - 1] ?? null
}
