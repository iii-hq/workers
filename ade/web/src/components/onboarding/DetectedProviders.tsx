import {
  Check,
  ChevronRight,
  CircleAlert,
  LoaderCircle,
} from '@iii-workers/icons'
import { useEffect, useRef } from 'react'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import {
  type AutoSetup,
  autoConnectPlan,
  readAutoSetup,
} from '@/lib/onboarding/auto'
import type { ProviderChoice } from '@/lib/onboarding/plan'
import { Button } from './controls'
import { Rows, StepHeader, StepLayout } from './parts'
import type { ActivityEntry, OnboardingController } from './use-onboarding'

/** What one detected provider is doing, as its row says it. */
type RowState = 'connected' | 'connecting' | 'failed'

/**
 * The providers this machine already has, read the same way first-run
 * setup reads them: the ones serving models now, and the ones that connect
 * with nothing typed (a signed-in coding agent; a key found only when no
 * subscription is there). `null` while the first scan has not answered.
 */
export function detectedProviders(
  snapshot: OnboardingController['snapshot'],
): AutoSetup | null {
  if (snapshot.tools === null) return null
  const setup = readAutoSetup(snapshot)
  return setup.serving.length + setup.connect.length > 0 ? setup : null
}

/**
 * The Providers step when this machine already has some: it says which were
 * found and starts using them at once, nothing to tick. Continue lands in
 * the chat. Choosing others is one click away for someone who wants a
 * different provider than the one found.
 */
export function DetectedProviders({
  onboarding,
  setup,
  onBack,
  onNext,
  onChoose,
}: {
  onboarding: OnboardingController
  setup: AutoSetup
  onBack: () => void
  onNext: () => void
  /** Show the full provider list instead. */
  onChoose: () => void
}) {
  const { snapshot, activity, running, run } = onboarding
  // What was found, in the order it reads best: connected, then connecting.
  const found: ProviderChoice[] = [
    ...setup.serving,
    ...setup.connect.map(({ choice }) => choice),
  ]
  const ids = new Set(found.map((choice) => choice.providerId))
  const log = activity.filter((entry) => entry.group === 'models')

  // Start using them as soon as the step shows, once.
  const started = useRef(false)
  useEffect(() => {
    if (started.current || running !== null) return
    started.current = true
    const plan = autoConnectPlan(setup, snapshot)
    if (plan.length > 0) void run('models', plan)
  }, [setup, snapshot, run, running])

  const serving = new Set(
    (snapshot.providers ?? [])
      .filter((provider) => ids.has(provider.id) && provider.modelCount > 0)
      .map((provider) => provider.id),
  )
  const stateOf = (choice: ProviderChoice): RowState => {
    if (serving.has(choice.providerId)) return 'connected'
    const wait = waitEntry(log, choice.title)
    if (wait?.status === 'failed' || wait?.status === 'skipped') return 'failed'
    return running === 'models' || !started.current ? 'connecting' : 'failed'
  }
  const anyConnected = found.some((choice) => stateOf(choice) === 'connected')
  const busy = running !== null
  const failed = !busy && !anyConnected && started.current

  return (
    <StepLayout
      onBack={onBack}
      backDisabled={busy}
      footer={
        <Button onClick={onNext} disabled={busy || !anyConnected}>
          {busy ? (
            <LoaderCircle
              className="animate-spin motion-reduce:animate-none"
              aria-hidden
            />
          ) : null}
          {busy ? 'Connecting' : 'Continue'}
        </Button>
      }
    >
      <StepHeader
        title={
          found.length === 1
            ? `Found ${found[0].title}`
            : `Found ${found.length} providers`
        }
        lead="Already on this machine, so there is nothing to set up. Add others any time from the model picker."
      />
      <Rows>
        {found.map((choice) => {
          const state = stateOf(choice)
          return (
            <div
              key={choice.providerId}
              className="flex items-start gap-3 px-4 py-3.5"
              data-provider={choice.providerId}
              data-state={state}
            >
              <ProviderIcon
                providerId={choice.providerId}
                label={choice.title}
                className="mt-0.5 size-5"
              />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex items-center justify-between gap-3">
                  <span className="truncate font-sans text-base font-medium leading-5.5 text-ink @lg:text-sm @lg:leading-5">
                    {choice.title}
                  </span>
                  <RowStatus state={state} />
                </span>
                <span className="text-pretty font-sans text-body leading-5 text-muted-foreground">
                  {foundBecause(choice)}
                </span>
              </span>
            </div>
          )
        })}
      </Rows>
      <Button
        variant="ghost"
        className="-mx-3 -mt-3 self-start"
        onClick={onChoose}
        disabled={busy}
      >
        <span className="text-ink">Choose other providers</span>
        <ChevronRight aria-hidden />
      </Button>
      {failed ? (
        <p
          role="alert"
          className="text-pretty font-sans text-body leading-5 text-muted-foreground"
        >
          {failureNote(log)} Choose other providers to connect one another way.
        </p>
      ) : null}
    </StepLayout>
  )
}

/** Why a provider counts as found, in the person's words. */
function foundBecause(choice: ProviderChoice): string {
  if (choice.kind === 'subscription') {
    return `Signed in on this machine · uses ${choice.provider.plan}`
  }
  if (choice.kind === 'key') return 'Your API key is on this machine'
  return 'Already connected'
}

/** The run's wait for this provider's models, latest first. */
function waitEntry(
  log: readonly ActivityEntry[],
  title: string,
): ActivityEntry | undefined {
  return [...log]
    .reverse()
    .find((entry) => entry.title === `Check that ${title} models are ready`)
}

function failureNote(log: readonly ActivityEntry[]): string {
  const failure = [...log].reverse().find((entry) => entry.status === 'failed')
  const note = failure?.note?.trim().replace(/[.\s]+$/, '')
  return note ? `${note}.` : 'It did not connect.'
}

function RowStatus({ state }: { state: RowState }) {
  if (state === 'connected') {
    return (
      <span className="flex shrink-0 items-center gap-1.5 font-sans text-sm text-ok">
        <Check className="size-4" strokeWidth={2} aria-hidden />
        Connected
      </span>
    )
  }
  if (state === 'failed') {
    return (
      <span className="flex shrink-0 items-center gap-1.5 font-sans text-sm text-muted-foreground">
        <CircleAlert className="size-4 text-attention" aria-hidden />
        Not connected
      </span>
    )
  }
  return (
    <span
      role="status"
      className="flex shrink-0 items-center gap-1.5 font-sans text-sm text-muted-foreground"
    >
      <LoaderCircle
        className="size-4 animate-spin motion-reduce:animate-none"
        aria-hidden
      />
      Connecting
    </span>
  )
}
