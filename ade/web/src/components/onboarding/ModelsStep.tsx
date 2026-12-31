import { LoaderCircle } from '@iii-workers/icons'
import type * as React from 'react'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { DeviceSignIn } from '@/components/chat/DeviceSignIn'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import {
  RegistrySearch,
  useRegistryProviders,
} from '@/components/RegistrySearch'
import { Skeleton } from '@/components/ui/Skeleton'
import { KEY_PROVIDERS, SUBSCRIPTION_PROVIDERS } from '@/lib/onboarding/catalog'
import {
  type ClaudeInstallOutcome,
  type ClaudeInstallProgress,
  installClaude,
} from '@/lib/onboarding/claude-install'
import { ownersOf } from '@/lib/onboarding/functions'
import {
  connectPlan,
  type KeyInput,
  type ProviderChoice,
  type ProviderSelection,
  providerChoices,
  registryChoices,
  type SubscriptionChoice,
} from '@/lib/onboarding/plan'
import { cn } from '@/lib/utils'
import { ClaudeInstallLine, ClaudeInstallLog } from './ClaudeInstallLine'
import { Button, Checkbox } from './controls'
import { DetectedProviders, detectedProviders } from './DetectedProviders'
import {
  CommandLine,
  defaultKeyInput,
  EngineLog,
  FooterHint,
  KeyField,
  keyInputReady,
  Rows,
  Section,
  StatusChip,
  StepHeader,
  StepLayout,
  Terminal,
  WaitingNotice,
} from './parts'
import { ScanButton } from './ScanButton'
import type { OnboardingController } from './use-onboarding'

interface Draft {
  /** Wanted connected: a connected provider unchecked is removed. */
  selected: boolean
  key?: KeyInput
}

/**
 * llm-router resolves `secret://` and `env://` references alike, so a
 * provider key can stay encrypted or live in this project's `.env`.
 */
const ROUTER_KEY_STORES = ['vault', 'env'] as const

/**
 * The one step that gets a model connected. Every provider has one place,
 * grouped by how it is paid for — a subscription a signed-in coding agent
 * already has, or an API key — and keeps that place whatever its state:
 * connected ones are simply checked, and unchecking one removes it. What
 * this machine already has starts checked, so most of the time there is
 * nothing to type.
 */
export function ModelsStep({
  onboarding,
  onBack,
  onNext,
}: {
  onboarding: OnboardingController
  onBack: () => void
  onNext: () => void
}) {
  // Decided once the first scan has answered, then kept: a provider that
  // connects (or blinks while it re-registers) must not swap the screen.
  const [view, setView] = useState<'detected' | 'choose' | null>(null)
  const { snapshot } = onboarding
  const ready = snapshot.tools !== null && snapshot.waitingFor.length === 0
  const detected = ready ? detectedProviders(snapshot) : null
  useEffect(() => {
    if (view !== null || !ready) return
    setView(detected ? 'detected' : 'choose')
  }, [view, ready, detected])
  if (view === 'detected' && detected) {
    return (
      <DetectedProviders
        onboarding={onboarding}
        setup={detected}
        onBack={onBack}
        onNext={onNext}
        onChoose={() => setView('choose')}
      />
    )
  }
  return (
    <ProviderChooser onboarding={onboarding} onBack={onBack} onNext={onNext} />
  )
}

/**
 * The full provider list, for a machine with nothing found (or someone who
 * wants another provider than the one found).
 */
export function ProviderChooser({
  onboarding,
  onBack,
  onNext,
}: {
  onboarding: OnboardingController
  onBack: () => void
  onNext: () => void
}) {
  const { snapshot, scanning, refresh, activity, running, run, signInNeeded } =
    onboarding
  const registry = useRegistryProviders({ active: snapshot.tools !== null })
  // The Directory can still be starting when the first scan finishes.
  const lastScan = useRef(snapshot)
  useEffect(() => {
    if (lastScan.current === snapshot) return
    lastScan.current = snapshot
    if (registry.manualReason && !registry.error && !registry.searching)
      registry.recheck()
  }, [snapshot, registry])
  const [drafts, setDrafts] = useState<ReadonlyMap<string, Draft>>(new Map())
  // The key provider the person just ticked: its key field takes the focus.
  const [justTicked, setJustTicked] = useState<string | null>(null)

  const choices = useMemo(
    () =>
      providerChoices({
        tools: snapshot.tools ?? [],
        providers: snapshot.providers ?? [],
        detections: snapshot.detections ?? [],
      }),
    [snapshot.tools, snapshot.providers, snapshot.detections],
  )
  const extra = useMemo(
    () => registryChoices(registry.workers ?? [], snapshot.installed, choices),
    [registry.workers, snapshot.installed, choices],
  )
  const subscriptions = useMemo(
    () =>
      catalogOrder(choices.filter((choice) => choice.kind === 'subscription')),
    [choices],
  )
  const keyed = useMemo(
    () => catalogOrder(choices.filter((choice) => choice.kind === 'key')),
    [choices],
  )
  // Providers that sign in from here (GitHub Copilot), and any other running
  // provider the router already serves models from.
  const devices = useMemo(
    () => choices.filter((choice) => choice.kind === 'device'),
    [choices],
  )
  const connectedOthers = useMemo(
    () => choices.filter((choice) => choice.kind === 'registry'),
    [choices],
  )
  const all = [
    ...subscriptions,
    ...keyed,
    ...devices,
    ...connectedOthers,
    ...extra,
  ]

  // Connected choices start checked, and recommended ones when nothing was
  // connected as the step opened; the user's own clicks win after. Read once,
  // at the first scan: a provider connecting from here (GitHub Copilot's
  // sign-in) must not uncheck the recommended ones still waiting.
  const nothingConnectedNow = !choices.some((choice) => choice.ready)
  const startedEmpty = useRef<boolean | null>(null)
  if (startedEmpty.current === null && snapshot.tools !== null) {
    startedEmpty.current = nothingConnectedNow
  }
  const nothingConnected = startedEmpty.current ?? nothingConnectedNow
  // A provider seen connected while the step is open stays checked: one that
  // blinks out (re-registering after another provider signed in) must not
  // read as the person's choice to drop it.
  const seenReady = useRef(new Set<string>())
  for (const choice of choices) {
    if (choice.ready) seenReady.current.add(choice.providerId)
  }
  const draftFor = (choice: ProviderChoice): Draft =>
    resolveDraft(drafts.get(choice.providerId), {
      selected:
        choice.ready ||
        seenReady.current.has(choice.providerId) ||
        preselected(choice, nothingConnected),
      key:
        choice.kind === 'key' ? defaultKeyInput(choice.detection) : undefined,
    })
  const update = (choice: ProviderChoice, next: Partial<Draft>) =>
    setDrafts((current) =>
      new Map(current).set(choice.providerId, { ...draftFor(choice), ...next }),
    )

  const firstScan = snapshot.tools === null
  const keysFound = keyed.some(
    (choice) =>
      choice.kind === 'key' &&
      choice.detection !== null &&
      (choice.detection.stored || choice.detection.sources.length > 0),
  )
  // A ticked provider still waiting on its sign-in joins the plan once a
  // scan finds it signed in; until then its row shows how.
  const selections: ProviderSelection[] = all
    .filter(
      (choice) =>
        !choice.ready &&
        draftFor(choice).selected &&
        !awaitingSignIn(choice, signInNeeded),
    )
    .map((choice) => ({ choice, key: draftFor(choice).key }))
  const removals = all.filter(
    (choice) => choice.ready && !draftFor(choice).selected,
  )
  const missingKey = selections.find(
    ({ choice, key }) => choice.kind === 'key' && !keyInputReady(key),
  )
  const incomplete = missingKey !== undefined
  const plan = connectPlan(
    selections,
    snapshot.installed,
    snapshot.envFile,
    removals,
  )
  const log = activity.filter((entry) => entry.group === 'models')
  // A failed Connect leaves a way on: retrying is not the only choice.
  const failed = log.at(-1)?.status === 'failed'
  // Nothing connects while the scan still waits on a worker (llm-router not
  // registered yet): the rows would be read from half a picture.
  const busy = running !== null || snapshot.waitingFor.length > 0
  const anyReady = all.some((choice) => choice.ready)
  const changes = selections.length + removals.length
  const needsKey = selections.filter(({ choice }) => choice.kind === 'key') as {
    choice: Extract<ProviderChoice, { kind: 'key' }>
    key?: KeyInput
  }[]
  // A provider serves models and nothing new waits to be connected (or the
  // last Connect failed on the rest): going on is the expected move.
  const continuePrimary = anyReady && (changes === 0 || failed)
  // Ticked, but still waiting on a sign-in (it joins once that lands).
  const waitingSignIn = all.find(
    (choice) =>
      !choice.ready &&
      draftFor(choice).selected &&
      awaitingSignIn(choice, signInNeeded),
  )
  const blocker = connectBlocker({
    missingKey,
    waitingSignIn,
    nothingToDo: !continuePrimary && changes === 0,
  })
  const continueRef = useRef<HTMLButtonElement>(null)
  // When Continue becomes the primary action, or a run ends with it there,
  // it takes the focus so Enter moves on: the Connect button that had it
  // was disabled while it ran, or is gone. Never pulled out of a text field.
  useEffect(() => {
    if (!continuePrimary || busy) return
    const active = document.activeElement
    // Text entry only: a checkbox that was just unticked hands over.
    if (
      active?.matches(
        'textarea, select, [contenteditable="true"], input:not([type="checkbox"]):not([type="radio"]):not([type="button"]):not([type="submit"])',
      )
    ) {
      return
    }
    continueRef.current?.focus()
  }, [continuePrimary, busy])

  // Once the changes land, setup moves on; a failure stays here with its log.
  const apply = async () => {
    if (!(await run('models', plan))) return
    setDrafts(draftsAfterConnect(drafts))
    onNext()
  }

  /** A sign-in from here landed: wait for its models, as Connect would. */
  const waitForSignedIn = (choice: ProviderChoice) =>
    void run('models', [
      {
        kind: 'wait-models',
        providerId: choice.providerId,
        title: choice.title,
      },
    ])

  const renderTile = (choice: ProviderChoice) => (
    <ProviderTile
      key={choice.providerId}
      choice={choice}
      selected={draftFor(choice).selected}
      disabled={busy || !usable(choice)}
      onToggle={(selected) => {
        if (selected && choice.kind === 'key') setJustTicked(choice.providerId)
        update(choice, { selected })
      }}
    />
  )

  return (
    <StepLayout
      footer={
        <>
          <Button variant="outline" onClick={onBack} disabled={busy}>
            Back
          </Button>
          <span className="flex min-w-0 items-center gap-2">
            {/* Why the primary button waits, said beside it. */}
            {blocker && !busy ? (
              <FooterHint target={blocker.target}>{blocker.text}</FooterHint>
            ) : null}
            {continuePrimary ? (
              // A provider already serves models: Continue is the primary
              // action and Enter takes it. After a Connect that failed on
              // another provider, retrying sits beside it.
              <>
                {changes > 0 ? (
                  <Button
                    variant="ghost"
                    onClick={() => void apply()}
                    disabled={busy || incomplete}
                  >
                    Try again
                  </Button>
                ) : null}
                <Button ref={continueRef} onClick={onNext} disabled={busy}>
                  Continue
                </Button>
              </>
            ) : (
              <>
                {(changes === 0 && !anyReady) || (failed && changes > 0) ? (
                  <Button variant="ghost" onClick={onNext} disabled={busy}>
                    Skip for now
                  </Button>
                ) : null}
                <Button
                  onClick={() => void apply()}
                  disabled={busy || changes === 0 || incomplete}
                >
                  {running === 'models' ? (
                    <LoaderCircle
                      className="animate-spin motion-reduce:animate-none"
                      aria-hidden
                    />
                  ) : null}
                  {running === 'models'
                    ? 'Connecting…'
                    : connectLabel(selections.length, removals.length)}
                </Button>
              </>
            )}
          </span>
        </>
      }
    >
      <StepHeader
        title="Connect a provider"
        lead="Bring a subscription you already use, or connect with an API key."
        action={
          <ScanButton
            scanning={scanning}
            disabled={busy}
            onScan={() => void refresh()}
          />
        }
      />

      {snapshot.waitingFor.length > 0 ? (
        <WaitingNotice>
          Waiting for {ownersOf(snapshot.waitingFor)} to start. The scan
          continues on its own.
        </WaitingNotice>
      ) : null}

      {snapshot.toolsError ? (
        <p
          role="alert"
          className="rounded-xl border border-alert/30 bg-alert-muted px-3 py-2 font-sans text-body text-ink"
        >
          Unable to scan this machine: {snapshot.toolsError}
        </p>
      ) : null}

      {firstScan ? (
        <Section title="Looking at this machine">
          <Rows>
            {[0, 1].map((key) => (
              <div key={key} className="flex h-11 items-center gap-3 px-3.5">
                <Skeleton className="size-4 rounded-sm" />
                <Skeleton className="h-3.5 w-40 max-w-[50%]" />
              </div>
            ))}
          </Rows>
        </Section>
      ) : (
        <>
          <Section title="Subscriptions" hint="uses your plan, no API key">
            <Rows>
              {subscriptions.map((choice) =>
                choice.kind === 'subscription' ? (
                  <SubscriptionRow
                    key={choice.providerId}
                    choice={choice}
                    selected={draftFor(choice).selected}
                    ticked={drafts.get(choice.providerId)?.selected === true}
                    disabled={busy}
                    onToggle={(selected) => update(choice, { selected })}
                    scanning={scanning}
                    onScan={() => void refresh()}
                    rejected={signInNeeded.has(choice.providerId)}
                    onSignedIn={() => waitForSignedIn(choice)}
                  />
                ) : null,
              )}
            </Rows>
          </Section>

          {devices.length > 0 ? (
            <Section
              title="Sign in from here"
              hint="uses your plan, no API key"
            >
              <Rows>
                {devices.map((choice) =>
                  choice.kind === 'device' ? (
                    <DeviceRow
                      key={choice.providerId}
                      choice={choice}
                      selected={draftFor(choice).selected}
                      disabled={busy}
                      onToggle={(selected) => update(choice, { selected })}
                      onConnected={() => waitForSignedIn(choice)}
                    />
                  ) : null,
                )}
              </Rows>
            </Section>
          ) : null}

          <Section
            title="API keys"
            hint={
              snapshot.detections !== null && !keysFound
                ? `none found in your shell profile or ${snapshot.envFile}`
                : 'billed by the provider'
            }
          >
            {/* A ticked provider's key opens right under its tile, full
                width; dense flow lets the next tile fill the gap beside it. */}
            <div className="grid grid-flow-dense gap-2 @sm:grid-cols-2">
              {[...keyed, ...connectedOthers].map((choice) => {
                const pending = needsKey.find(
                  (entry) => entry.choice.providerId === choice.providerId,
                )
                return pending ? (
                  <KeyCard
                    key={choice.providerId}
                    choice={pending.choice}
                    value={pending.key}
                    disabled={busy}
                    autoFocus={justTicked === choice.providerId}
                    onToggle={(selected) => update(choice, { selected })}
                    onChange={(next) => update(choice, { key: next })}
                    envFile={snapshot.envFile}
                  />
                ) : (
                  renderTile(choice)
                )
              })}
            </div>
          </Section>

          {registry.manualReason || registry.error || registry.searching ? (
            <RegistrySearch
              reason={registry.manualReason}
              trigger={registry.trigger}
              searchOnce={registry.searchOnce}
              failed={registry.error}
              searching={registry.searching}
              disabled={busy}
            />
          ) : null}
          {registry.result}
          {extra.length > 0 ? (
            <Section
              title="More providers"
              hint="adds the worker; finish setup in the model picker"
            >
              <div className="grid gap-2 @sm:grid-cols-2">
                {extra.map(renderTile)}
              </div>
            </Section>
          ) : null}
        </>
      )}

      <EngineLog
        plan={plan}
        entries={log}
        running={running === 'models'}
        onSkip={onboarding.skipStep}
      />
    </StepLayout>
  )
}

/**
 * After Connect: every checkbox stays as the person left it — a recommended
 * choice they unchecked must not come back checked — and typed keys are
 * dropped so a key is not kept in memory once stored.
 */
export function draftsAfterConnect(
  drafts: ReadonlyMap<string, Draft>,
): ReadonlyMap<string, Draft> {
  return new Map(
    [...drafts].map(([id, draft]) => [id, { selected: draft.selected }]),
  )
}

/** The person's draft over the default; a dropped key falls back to it. */
export function resolveDraft(draft: Draft | undefined, fallback: Draft): Draft {
  if (!draft) return fallback
  return { ...draft, key: draft.key ?? fallback.key }
}

/**
 * Whether a choice starts checked. Recommendations are a starting point for
 * the first connection only: once a provider is connected, coming back to
 * this step (Back, or reopening setup) never re-checks the ones the person
 * left out.
 */
export function preselected(
  choice: ProviderChoice,
  nothingConnected: boolean,
): boolean {
  return (
    nothingConnected && choice.recommended && !choice.ready && usable(choice)
  )
}

/**
 * A provider that signs in from here with a device code (GitHub Copilot).
 * Optional: ticking it opens the sign-in below the row, unticking closes it
 * (and stops asking GitHub). Once signed in it is an ordinary checked row.
 */
function DeviceRow({
  choice,
  selected,
  disabled,
  onToggle,
  onConnected,
}: {
  choice: Extract<ProviderChoice, { kind: 'device' }>
  selected: boolean
  disabled: boolean
  onToggle: (selected: boolean) => void
  onConnected: () => void
}) {
  const id = useId()
  return (
    <div
      data-setup-target={choice.providerId}
      className={cn(
        'flex flex-col gap-1 px-3.5 py-2.5 transition-colors duration-150 ease-[var(--motion-ease-standard)]',
        selected && 'bg-surface-selected',
      )}
    >
      <div className="flex items-start gap-3">
        <ProviderIcon
          providerId={choice.providerId}
          label={choice.title}
          className="mt-0.5 size-4 shrink-0"
        />
        <label
          htmlFor={id}
          className={cn(
            'flex min-w-0 flex-1 flex-col gap-px',
            !disabled && 'cursor-pointer',
          )}
        >
          <span className="font-sans text-body font-medium leading-5 text-ink">
            {choice.title}
          </span>
          <span className="text-pretty font-sans text-body leading-5 text-muted-foreground">
            {choice.reason}
          </span>
        </label>
        <span className="flex h-5 items-center gap-3">
          <ChoiceStatus choice={choice} selected={selected} />
          <Checkbox
            id={id}
            aria-label={`Connect ${choice.title}`}
            checked={selected}
            disabled={disabled}
            onChange={(event) => onToggle(event.currentTarget.checked)}
          />
        </span>
      </div>
      {choice.ready || !selected ? null : (
        <div className="pl-7">
          <DeviceSignIn
            provider={choice.provider}
            installed={choice.installed}
            heading={false}
            onConnected={onConnected}
          />
        </div>
      )}
    </div>
  )
}

/**
 * What the primary button waits on, most pressing first: a key still to
 * paste, a sign-in still to finish, or nothing ticked yet. `target` names
 * the row the hint jumps to.
 */
export function connectBlocker({
  missingKey,
  waitingSignIn,
  nothingToDo,
}: {
  missingKey?: ProviderSelection
  waitingSignIn?: ProviderChoice
  nothingToDo: boolean
}): { text: string; target?: string } | null {
  if (missingKey) {
    const { choice, key } = missingKey
    const typed = key?.mode === 'paste' ? key.value.trim().length : 0
    return {
      text:
        typed > 0
          ? `That ${choice.title} key looks too short`
          : `Paste your ${choice.title} key to connect`,
      target: choice.providerId,
    }
  }
  if (!nothingToDo) return null
  if (waitingSignIn) {
    // Installed from its own row, which has no Scan again while it runs.
    const installsHere =
      waitingSignIn.kind === 'subscription' &&
      waitingSignIn.providerId === 'claude-code' &&
      waitingSignIn.tool?.installed === false
    return {
      text: installsHere
        ? `Finish setting up ${waitingSignIn.title}`
        : waitingSignIn.kind === 'device'
          ? `Finish signing in to ${waitingSignIn.title}`
          : `Sign in to ${waitingSignIn.title}, then scan again`,
      target: waitingSignIn.providerId,
    }
  }
  return { text: 'Tick a provider to connect it' }
}

/**
 * A ticked key provider: its tile grows into the key field, right where it
 * was ticked, instead of a card at the end of the list.
 */
function KeyCard({
  choice,
  value,
  disabled,
  autoFocus,
  onToggle,
  onChange,
  envFile,
}: {
  choice: Extract<ProviderChoice, { kind: 'key' }>
  value: KeyInput | undefined
  disabled: boolean
  autoFocus: boolean
  onToggle: (selected: boolean) => void
  onChange: (next: KeyInput) => void
  envFile: string
}) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!autoFocus) return
    const input = ref.current?.querySelector<HTMLInputElement>(
      'input[type="password"]',
    )
    input?.focus({ preventScroll: true })
    ref.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' })
  }, [autoFocus])
  return (
    <div
      ref={ref}
      data-setup-target={choice.providerId}
      className="flex flex-col rounded-lg border border-input bg-surface-selected @sm:col-span-2"
    >
      <Checkbox
        aria-label={`Connect ${choice.title}`}
        title={choice.reason}
        checked
        disabled={disabled}
        onChange={(event) => onToggle(event.currentTarget.checked)}
        className="flex h-10 flex-row-reverse px-3"
        label={
          <span className="flex min-w-0 items-center gap-2.5">
            <ProviderIcon
              providerId={choice.providerId}
              label={choice.title}
              className="size-4 shrink-0"
            />
            <span className="min-w-0 flex-1 truncate text-body font-medium text-ink">
              {choice.title}
            </span>
            <span className="hidden font-mono text-xs font-normal text-muted-foreground @sm:inline">
              {choice.provider.envVar}
            </span>
            <ChoiceStatus choice={choice} selected />
          </span>
        }
      />
      <KeyField
        envVar={choice.provider.envVar}
        detection={choice.detection}
        value={value}
        onChange={onChange}
        keysUrl={choice.provider.keysUrl}
        stores={ROUTER_KEY_STORES}
        envFile={envFile}
        className="border-t border-border px-3 py-3"
      />
    </div>
  )
}

function connectLabel(adds: number, removes: number): string {
  if (removes === 0) {
    return adds > 1 ? `Connect ${adds} providers` : 'Connect'
  }
  if (adds === 0) {
    return removes > 1 ? `Remove ${removes} providers` : 'Remove provider'
  }
  return `Apply ${adds + removes} changes`
}

/**
 * The provider's state, said in the place the provider already is: its
 * model count once connected, what unchecking will do, a key that was
 * found.
 */
function ChoiceStatus({
  choice,
  selected,
  rejected = false,
}: {
  choice: ProviderChoice
  selected: boolean
  /** The provider turned down the sign-in this machine has. */
  rejected?: boolean
}) {
  if (choice.ready) {
    return selected ? (
      <StatusChip tone="ok">
        {choice.modelCount} {choice.modelCount === 1 ? 'model' : 'models'}
      </StatusChip>
    ) : (
      <StatusChip tone="warn">Will be removed</StatusChip>
    )
  }
  if (choice.kind === 'subscription') {
    if (rejected) return <StatusChip tone="warn">Sign-in rejected</StatusChip>
    if (choice.usable) return <StatusChip tone="neutral">Signed in</StatusChip>
    return choice.tool?.installed ? (
      <StatusChip tone="warn">Not signed in</StatusChip>
    ) : (
      <StatusChip tone="neutral">Not installed</StatusChip>
    )
  }
  if (choice.kind === 'key' && choice.recommended) {
    return <StatusChip tone="neutral">Key found</StatusChip>
  }
  return null
}

/**
 * A compact provider: the whole tile toggles it, the checkbox stays the
 * accessible control.
 */
function ProviderTile({
  choice,
  selected,
  disabled,
  onToggle,
}: {
  choice: ProviderChoice
  selected: boolean
  disabled: boolean
  onToggle: (selected: boolean) => void
}) {
  return (
    <Checkbox
      aria-label={`Connect ${choice.title}`}
      title={choice.reason}
      checked={selected}
      disabled={disabled}
      onChange={(event) => onToggle(event.currentTarget.checked)}
      className={cn(
        'flex h-10 flex-row-reverse rounded-md border px-3 transition-[background-color,border-color] duration-150 ease-[var(--motion-ease-standard)]',
        selected ? 'border-input bg-surface-selected' : 'border-border bg-card',
        !disabled && !selected && 'hover:bg-surface-hover',
      )}
      label={
        <span className="flex min-w-0 items-center gap-2.5">
          <ProviderIcon
            providerId={choice.providerId}
            label={choice.title}
            className="size-4 shrink-0"
          />
          <span className="min-w-0 flex-1 truncate text-body font-medium text-ink">
            {choice.title}
          </span>
          <ChoiceStatus choice={choice} selected={selected} />
        </span>
      }
    />
  )
}

/**
 * Installs Claude Code while `wanted`, once: it follows the install until it
 * ends or `wanted` turns false (the worker carries on by itself), and starts
 * again only from `retry`.
 */
function useClaudeInstall(wanted: boolean, onInstalled: () => void) {
  const [progress, setProgress] = useState<ClaudeInstallProgress | null>(null)
  const [outcome, setOutcome] = useState<ClaudeInstallOutcome | null>(null)
  const following = useRef<AbortController | null>(null)
  const onInstalledRef = useRef(onInstalled)
  onInstalledRef.current = onInstalled

  const start = useCallback(() => {
    const abort = new AbortController()
    following.current = abort
    setProgress(null)
    setOutcome(null)
    void installClaude({ onProgress: setProgress, signal: abort.signal }).then(
      (ended) => {
        if (!ended) return
        setOutcome(ended)
        if (ended.kind === 'succeeded') onInstalledRef.current()
      },
    )
  }, [])

  useEffect(() => {
    if (!wanted) return
    start()
    return () => following.current?.abort()
  }, [wanted, start])

  return { progress, outcome, retry: start }
}

/**
 * A coding agent: what it pays with, and — until it is signed in on this
 * machine — the exact commands that get it there. When the provider turned
 * that sign-in down, and can sign in from here, its sign-in comes first.
 * Claude Code missing from this machine is installed from here once the
 * person ticks it; its commands show when that did not work. On a row that
 * started checked they show at once, beside a button that installs it.
 */
function SubscriptionRow({
  choice,
  selected,
  ticked,
  disabled,
  onToggle,
  scanning,
  onScan,
  rejected: signInRejected,
  onSignedIn,
}: {
  choice: SubscriptionChoice
  selected: boolean
  /** Checked by the person, not by default. */
  ticked: boolean
  disabled: boolean
  onToggle: (selected: boolean) => void
  scanning: boolean
  onScan: () => void
  /** A run found the provider rejecting this machine's sign-in. */
  rejected: boolean
  /** The sign-in from here landed. */
  onSignedIn: () => void
}) {
  const { tool, provider } = choice
  const id = useId()
  const rejected = signInRejected && !choice.ready
  const needsSetup = !choice.ready && (!choice.usable || rejected)
  const deviceLogin = rejected ? provider.deviceLogin : undefined
  const claudeCode = provider.toolId === 'claude-code'
  // Only a scan that answered can say it is missing.
  const missing =
    needsSetup && selected && claudeCode && tool?.installed === false
  // Nothing is downloaded that the person did not ask for.
  const [asked, setAsked] = useState(false)
  const installs = missing && (ticked || asked)
  const install = useClaudeInstall(installs, onScan)
  const installing = installs && !install.outcome
  const failure =
    installs && install.outcome?.kind === 'failed' ? install.outcome : null
  // Installed a moment ago, before the scan that follows has seen it.
  const installed =
    installs && install.outcome?.kind === 'succeeded' ? install.outcome : null
  const cliInstalled = tool?.installed || installed !== null
  // By its path: a shell may not have the installer's folder on its PATH.
  // Not quoted, or the shell would not expand its `~`.
  const claudePath =
    tool?.binary_path ??
    installed?.path ??
    (cliInstalled ? null : '~/.local/bin/claude')
  const signIn =
    claudeCode && claudePath
      ? claudePath.replaceAll(' ', '\\ ')
      : provider.signIn
  return (
    <div
      data-setup-target={choice.providerId}
      className={cn(
        'flex flex-col gap-1 px-3.5 py-2.5 transition-colors duration-150 ease-[var(--motion-ease-standard)]',
        selected && 'bg-surface-selected',
      )}
    >
      <div className="flex items-start gap-3">
        <ProviderIcon
          providerId={choice.providerId}
          label={choice.title}
          className="mt-0.5 size-4 shrink-0"
        />
        <label
          htmlFor={id}
          className={cn(
            'flex min-w-0 flex-1 flex-col gap-px',
            !disabled && 'cursor-pointer',
          )}
        >
          <span className="font-sans text-body font-medium leading-5 text-ink">
            {choice.title}
          </span>
          <span className="text-pretty font-sans text-body leading-5 text-muted-foreground">
            {subscriptionLine(choice, rejected, installing)}
          </span>
          {tool?.signed_in && tool.credentials_path ? (
            <span className="sr-only">
              Sign-in at{' '}
              <span className="font-mono text-xs">{tool.credentials_path}</span>
            </span>
          ) : null}
        </label>
        <span className="flex h-5 items-center gap-3">
          <ChoiceStatus
            choice={choice}
            selected={selected}
            rejected={rejected}
          />
          <Checkbox
            id={id}
            aria-label={`Connect ${choice.title}`}
            checked={selected}
            disabled={disabled}
            onChange={(event) => onToggle(event.currentTarget.checked)}
          />
        </span>
      </div>
      {/* Ticked but not signed in: the commands that get it there. */}
      {installing ? (
        <div className="mt-1.5 pl-7">
          {install.progress ? (
            <ClaudeInstallLine progress={install.progress} />
          ) : null}
        </div>
      ) : needsSetup && selected ? (
        <div className="mt-1.5 flex flex-col gap-1.5 pl-7">
          {failure ? (
            <>
              <div className="flex items-center gap-3">
                <p
                  role="alert"
                  className="min-w-0 flex-1 text-pretty break-words font-sans text-body leading-5 text-alert"
                >
                  {failure.error}
                </p>
                <Button variant="outline" size="sm" onClick={install.retry}>
                  Try again
                </Button>
              </div>
              <ClaudeInstallLog log={failure.log} />
            </>
          ) : null}
          {missing && !installs ? (
            <Button
              variant="outline"
              size="sm"
              className="self-start"
              disabled={disabled}
              onClick={() => setAsked(true)}
            >
              Install {choice.title}
            </Button>
          ) : null}
          {deviceLogin ? (
            <DeviceSignIn
              provider={deviceLogin}
              installed={choice.installed}
              heading={false}
              onConnected={onSignedIn}
            />
          ) : null}
          <Terminal>
            {!cliInstalled ? <CommandLine command={provider.install} /> : null}
            <CommandLine command={signIn} note={provider.signInNote} />
          </Terminal>
          {/* Flush with the terminal on both edges: the hint starts where
              it starts, and Scan again has a surface whose edge meets its
              right edge (a ghost button's glyphs sat inset). */}
          <div className="flex min-h-7 items-center gap-3">
            <span className="min-w-0 flex-1 text-pretty font-sans text-body text-muted-foreground">
              {deviceLogin
                ? 'Or run this in a terminal, then scan again.'
                : `${missing && !installs ? 'Or run' : 'Run'} ${cliInstalled ? 'this' : 'these'} in a terminal, then scan again. ${choice.title} connects once it is signed in.`}
            </span>
            <span className="shrink-0">
              <ScanButton
                scanning={scanning}
                onScan={onScan}
                variant="outline"
              />
            </span>
          </div>
        </div>
      ) : null}
    </div>
  )
}

function subscriptionLine(
  choice: SubscriptionChoice,
  rejected: boolean,
  installing: boolean,
): React.ReactNode {
  const { tool, provider } = choice
  if (rejected) {
    return `${choice.title} rejected the sign-in on this machine. Sign in again to use ${provider.plan}.`
  }
  if (choice.ready || choice.usable) return `Uses ${provider.plan}.`
  if (installing) {
    return `Not on this machine yet. Sign in once it is installed to use ${provider.plan}.`
  }
  if (!tool?.installed) {
    return `Not on this machine yet. Install it and sign in to use ${provider.plan}.`
  }
  if (tool.sign_in_note) return `${sentence(tool.sign_in_note)}.`
  return `Installed, but not signed in. Sign in to use ${provider.plan}.`
}

function sentence(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1)
}

const CATALOG_ORDER = new Map(
  [...SUBSCRIPTION_PROVIDERS, ...KEY_PROVIDERS].map((provider, index) => [
    provider.worker,
    index,
  ]),
)

/**
 * Catalog order: `providerChoices` ranks connected ones first, which would
 * move a provider the moment it connects.
 */
function catalogOrder(choices: ProviderChoice[]): ProviderChoice[] {
  const index = (choice: ProviderChoice) =>
    CATALOG_ORDER.get(choice.worker) ?? CATALOG_ORDER.size
  return [...choices].sort((a, b) => index(a) - index(b))
}

/**
 * Ticked, but nothing to connect yet: a coding agent not signed in on this
 * machine (or whose sign-in its provider rejected), or a device sign-in that
 * has not landed.
 */
function awaitingSignIn(
  choice: ProviderChoice,
  signInNeeded: ReadonlySet<string>,
): boolean {
  if (choice.ready) return false
  if (choice.kind === 'device') return true
  return (
    choice.kind === 'subscription' &&
    (!choice.usable || signInNeeded.has(choice.providerId))
  )
}

/** A subscription provider needs its CLI signed in on this machine. */
function usable(choice: ProviderChoice): boolean {
  return choice.kind !== 'subscription' || choice.usable || choice.ready
}
