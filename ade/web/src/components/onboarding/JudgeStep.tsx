import type { LucideIcon } from '@iii-workers/icons'
import {
  Cloud,
  Cpu,
  LoaderCircle,
  MousePointerClick,
  SearchCode,
  Wrench,
} from '@iii-workers/icons'
import type * as React from 'react'
import { useEffect, useId, useRef, useState } from 'react'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { judgeMark } from '@/lib/judge-marks'
import {
  JUDGE_OPTIONS,
  JUDGE_USES,
  type JudgeOption,
  type JudgeUseId,
} from '@/lib/onboarding/catalog'
import { ownersOf } from '@/lib/onboarding/functions'
import {
  type JudgeSelection,
  judgePlan,
  judgeViaReady,
  type KeyInput,
} from '@/lib/onboarding/plan'
import { cn } from '@/lib/utils'
import { Button, Checkbox } from './controls'
import {
  defaultKeyInput,
  EngineLog,
  FooterHint,
  KeyField,
  keyInputReady,
  Section,
  StatusChip,
  StepHeader,
  StepLayout,
  type StepPosition,
  stepEyebrow,
  WaitingNotice,
} from './parts'
import type { OnboardingController } from './use-onboarding'

const USE_ICONS: Record<JudgeUseId, LucideIcon> = {
  search: SearchCode,
  repair: Wrench,
  browser: MousePointerClick,
}

/**
 * The choices, split by what they need: a hosted judge takes an API key (its
 * field opens when it is ticked), a local one downloads a model and needs no
 * key. Saying so up front answers "where does the key go" before it is asked.
 */
const JUDGE_GROUPS: readonly {
  id: string
  label: string
  icon: LucideIcon
  includes: (option: JudgeOption) => boolean
}[] = [
  {
    id: 'hosted',
    label: 'Hosted · needs an API key',
    icon: Cloud,
    includes: (option) => option.envVar !== undefined,
  },
  {
    id: 'local',
    label: 'On this machine · no key needed',
    icon: Cpu,
    includes: (option) => option.envVar === undefined,
  },
]

/**
 * Judge, optional. Any number of strategies can answer; the hub sends a
 * request to its default — the one it is configured with when that is
 * still checked, otherwise the first checked — and a request may still
 * name another. Running strategies start checked and unchecking one
 * removes it, the same as a provider in the models step.
 *
 * The step reads top to bottom as: what Judge does (three uses, one line
 * each), then the one thing to do here — tick the strategies that should
 * answer — then the button that makes it so.
 */
export function JudgeStep({
  onboarding,
  position,
  onBack,
  onNext,
}: {
  onboarding: OnboardingController
  position?: StepPosition
  onBack: () => void
  /** The strategies answering, default first; empty when skipped. */
  onNext: (judges: JudgeOption[]) => void
}) {
  const { snapshot, activity, running, run } = onboarding
  const installed = (option: JudgeOption) =>
    onboarding.judgeInstalled && snapshot.installed.has(option.worker)
  const anyInstalled = JUDGE_OPTIONS.some(installed)
  const [drafts, setDrafts] = useState<ReadonlyMap<string, boolean>>(new Map())
  const [keys, setKeys] = useState<ReadonlyMap<string, KeyInput>>(new Map())
  const log = activity.filter((entry) => entry.group === 'judge')
  // Nothing applies while the scan still waits on a worker: the plan would
  // be built on half a picture.
  const busy = running !== null || snapshot.waitingFor.length > 0

  /** A key for `option` is on this machine (stored, or in a shell file). */
  const keyFound = (option: JudgeOption) => {
    const detection =
      snapshot.detections?.find((entry) => entry.name === option.envVar) ?? null
    return (
      detection !== null && (detection.stored || detection.sources.length > 0)
    )
  }
  // Running without a key (Jev comes in with the hub): a key makes it
  // answer, but setup never waits on one the person does not have.
  const keyless = (option: JudgeOption) =>
    installed(option) && snapshot.judgeKeyless.has(option.id)
  // A judge that can answer with a sign-in this machine already has (Codex
  // connected in the models step): no key to find, nothing to paste.
  const throughSignIn = (option: JudgeOption) =>
    judgeViaReady(option, snapshot.providers) &&
    (!installed(option) || keyless(option))
  const anyAnswering = JUDGE_OPTIONS.some(
    (option) => installed(option) && !keyless(option),
  )
  // Running strategies start checked; on a fresh setup, the recommended
  // one — when its key is here. Ticked without a key, it only blocked Apply
  // until the person found the box to untick. One that needs no key starts
  // checked whenever nothing answers yet.
  const checked = (option: JudgeOption) =>
    drafts.get(option.id) ??
    ((throughSignIn(option) && !anyAnswering) ||
      (anyInstalled
        ? installed(option)
        : option.recommended === true &&
          (option.envVar === undefined || keyFound(option))))
  /** A hosted judge being added needs its key before it can run. */
  const needsKey = (option: JudgeOption) =>
    option.envVar !== undefined && !installed(option) && !throughSignIn(option)
  /** The key field's draft, for every hosted judge that may take one. */
  const draftKey = (option: JudgeOption) => {
    if (
      !option.envVar ||
      throughSignIn(option) ||
      (!needsKey(option) && !keyless(option))
    ) {
      return undefined
    }
    const detection =
      snapshot.detections?.find((entry) => entry.name === option.envVar) ?? null
    return keys.get(option.id) ?? defaultKeyInput(detection)
  }
  /** The key the plan stores: required for a new judge, optional for a keyless one. */
  const keyFor = (option: JudgeOption) => {
    const draft = draftKey(option)
    if (needsKey(option)) return draft
    return draft && keyInputReady(draft) ? draft : undefined
  }

  const chosen = JUDGE_OPTIONS.filter(checked)
  const current = snapshot.judgeProvider
  // The default: the hub's current choice when it is still checked and can
  // answer, else the first checked judge that can. A running judge with no
  // key (Jev from the template) never stays the default over one that
  // answers: the check that follows would ask it and fail.
  const answers = (option: JudgeOption) => {
    if (!keyless(option) || throughSignIn(option)) return true
    const draft = draftKey(option)
    return draft !== undefined && keyInputReady(draft)
  }
  // While the hub's default is unknown (its read failed), nothing claims
  // to be it: the plan leaves the setting alone and the step says so.
  const defaultUnknown = current === undefined
  const primary = defaultUnknown
    ? (chosen[0] ?? null)
    : (chosen.find((option) => option.id === current && answers(option)) ??
      chosen.find(answers) ??
      chosen[0] ??
      null)
  const ordered = primary
    ? [primary, ...chosen.filter((option) => option !== primary)]
    : []
  const selections: JudgeSelection[] = ordered.map((option) => ({
    option,
    key: keyFor(option),
    ...(throughSignIn(option) ? { via: true } : {}),
  }))
  const removals = JUDGE_OPTIONS.filter(
    (option) => installed(option) && !checked(option),
  )
  // The last check failed (a judge that could not answer): the retry runs
  // it again even when nothing else is left to change.
  const lastFailed = log.at(-1)?.status === 'failed'
  const plan = judgePlan(selections, snapshot.installed, {
    removals,
    currentDefault: current ?? null,
    defaultUnknown,
    recheck: lastFailed,
  })
  const missingKey = selections.find(
    ({ option, key }) => needsKey(option) && !keyInputReady(key),
  )
  const incomplete = missingKey !== undefined
  /** The judges that answer if the person moves on without applying. */
  const answering = ordered.filter(
    (option) => installed(option) && !keyless(option),
  )

  // Arriving here by keyboard, Enter should move on, never back: the focus
  // starts on the step's primary action (Continue, Skip, or Apply).
  const footerRef = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    const buttons = footerRef.current?.querySelectorAll<HTMLButtonElement>(
      'button:not(:disabled)',
    )
    const primary = buttons?.[buttons.length - 1]
    primary?.focus({ preventScroll: true })
  }, [])

  // Once the strategies are set up, setup moves on; a failure stays here.
  const apply = async () => {
    if (!(await run('judge', plan))) return
    setDrafts(new Map())
    setKeys(new Map())
    onNext(ordered)
  }

  return (
    <StepLayout
      footer={
        <>
          <Button variant="outline" onClick={onBack} disabled={busy}>
            Back
          </Button>
          <span ref={footerRef} className="flex min-w-0 items-center gap-2">
            {plan.length === 0 ? (
              <Button onClick={() => onNext(answering)} disabled={busy}>
                {answering.length > 0 ? 'Continue' : 'Skip'}
              </Button>
            ) : (
              <>
                {/* A key the person does not have never blocks setup: the
                    hint says what Apply waits on, and Skip goes on without it. */}
                {missingKey && !busy ? (
                  <FooterHint target={`judge-${missingKey.option.id}`}>
                    Paste your{' '}
                    {missingKey.option.keyOwner ?? missingKey.option.title} key
                    to apply
                  </FooterHint>
                ) : null}
                {!anyInstalled || incomplete ? (
                  <Button
                    variant="ghost"
                    onClick={() => onNext(answering)}
                    disabled={busy}
                  >
                    Skip
                  </Button>
                ) : null}
                <Button
                  onClick={() => void apply()}
                  disabled={busy || incomplete}
                >
                  {running === 'judge' ? (
                    <LoaderCircle
                      className="animate-spin motion-reduce:animate-none"
                      aria-hidden
                    />
                  ) : null}
                  {running === 'judge'
                    ? 'Setting up'
                    : anyInstalled
                      ? 'Apply changes'
                      : 'Set up a decision model'}
                </Button>
              </>
            )}
          </span>
        </>
      }
    >
      <StepHeader
        eyebrow={stepEyebrow(position)}
        badge="Optional"
        title="Add a decision model"
        lead="A small, fast model that takes the harness's little decisions off your main model's plate."
      />

      {snapshot.waitingFor.length > 0 ? (
        <WaitingNotice>
          Waiting for {ownersOf(snapshot.waitingFor)} to start. The scan
          continues on its own.
        </WaitingNotice>
      ) : null}

      {defaultUnknown && anyInstalled ? (
        <p
          role="status"
          className="rounded-xl border border-border bg-card px-3.5 py-2.5 font-sans text-body leading-5 text-muted-foreground"
        >
          Judge's default could not be read; it is left as it is. Scan again to
          read it.
        </p>
      ) : null}

      <ul
        aria-label="What a decision model does"
        className="-mt-2 flex flex-wrap gap-x-5 gap-y-2"
      >
        {JUDGE_USES.map((use) => {
          const Icon = USE_ICONS[use.id]
          return (
            <li
              key={use.id}
              title={use.short}
              className="inline-flex items-center gap-1.5 text-body leading-5 text-muted-foreground"
            >
              <Icon
                className="size-4 shrink-0 text-ink"
                strokeWidth={1.75}
                aria-hidden
              />
              {use.where}
            </li>
          )
        })}
      </ul>

      <Section
        title="Choose who answers"
        hint={
          anyInstalled
            ? 'tick to add, untick to remove'
            : 'tick one or more; the first answers by default'
        }
      >
        <div className="flex flex-col gap-5">
          {JUDGE_GROUPS.map((group) => (
            <div key={group.id} className="flex flex-col gap-2">
              <p className="flex items-center gap-1.5 text-xs font-medium leading-4 text-ink-faint">
                <group.icon
                  className="size-4 shrink-0"
                  strokeWidth={1.75}
                  aria-hidden
                />
                {/* A hosted judge that borrows a sign-in needs no key: the
                    group's heading must not say it does. */}
                {group.id === 'hosted' && JUDGE_OPTIONS.some(throughSignIn)
                  ? 'Hosted · an API key, or a sign-in you already have'
                  : group.label}
              </p>
              {JUDGE_OPTIONS.filter(group.includes).map((option) => (
                <JudgeRow
                  key={option.id}
                  option={option}
                  checked={checked(option)}
                  running={installed(option)}
                  keyless={keyless(option) && !throughSignIn(option)}
                  throughSignIn={throughSignIn(option)}
                  isDefault={
                    !defaultUnknown && primary === option && chosen.length > 1
                  }
                  showRecommended={!anyInstalled}
                  disabled={busy}
                  onToggle={(next) =>
                    setDrafts((current) =>
                      new Map(current).set(option.id, next),
                    )
                  }
                  keyField={
                    checked(option) &&
                    option.envVar &&
                    !throughSignIn(option) &&
                    (needsKey(option) || keyless(option)) ? (
                      <KeyField
                        envVar={option.envVar}
                        detection={
                          snapshot.detections?.find(
                            (entry) => entry.name === option.envVar,
                          ) ?? null
                        }
                        value={draftKey(option)}
                        onChange={(next) =>
                          setKeys((current) =>
                            new Map(current).set(option.id, next),
                          )
                        }
                        keysUrl={option.keysUrl}
                        className="border-t border-border px-3.5 py-3"
                      />
                    ) : null
                  }
                />
              ))}
            </div>
          ))}
        </div>
        <p className="text-pretty text-body leading-5 text-muted-foreground">
          Without a decision model, function search falls back to keyword
          matching and a broken function call goes back to the main model.
        </p>
      </Section>

      <EngineLog
        plan={plan}
        entries={log}
        running={running === 'judge'}
        onSkip={onboarding.skipStep}
      />
    </StepLayout>
  )
}

/**
 * One strategy to tick: the box leads the row so the choice reads as a
 * choice, the title and its state follow, and where it runs sits under the
 * summary with a glyph for hosted or local.
 */
function JudgeRow({
  option,
  checked,
  running,
  keyless,
  throughSignIn,
  isDefault,
  showRecommended,
  disabled,
  onToggle,
  keyField,
}: {
  option: JudgeOption
  checked: boolean
  running: boolean
  /** Running, but it has no key to answer with. */
  keyless: boolean
  /** Answers with a sign-in this machine has (Codex): no key of its own. */
  throughSignIn: boolean
  isDefault: boolean
  showRecommended: boolean
  disabled: boolean
  onToggle: (checked: boolean) => void
  keyField: React.ReactNode
}) {
  const id = useId()
  return (
    <div
      data-selected={checked || undefined}
      data-setup-target={`judge-${option.id}`}
      className={cn(
        'flex flex-col rounded-xl border transition-colors duration-(--motion-duration-control) ease-(--motion-ease-standard)',
        checked ? 'border-input bg-surface-selected' : 'border-border bg-card',
        !disabled && !checked && 'hover:bg-surface-hover',
      )}
    >
      <div className="flex items-start gap-3 px-3.5 py-3">
        <Checkbox
          id={id}
          aria-label={`Answer with ${option.title}`}
          checked={checked}
          disabled={disabled}
          onChange={(event) => onToggle(event.currentTarget.checked)}
          className="h-5"
        />
        <label
          htmlFor={id}
          className={cn(
            'flex min-w-0 flex-1 flex-col gap-0.5',
            !disabled && 'cursor-pointer',
          )}
        >
          <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <ProviderIcon
              iconSvg={judgeMark(option.id)}
              providerId={`judge-${option.id}`}
              label={option.title}
            />
            <span className="font-sans text-sm font-medium leading-5 text-ink">
              {option.title}
            </span>
            {running && !checked ? (
              <StatusChip tone="warn">Will be removed</StatusChip>
            ) : running && keyless ? (
              <StatusChip tone="warn">No key yet</StatusChip>
            ) : running && !throughSignIn ? (
              <StatusChip tone="ok">Running</StatusChip>
            ) : throughSignIn ? (
              <StatusChip tone="neutral">No key needed</StatusChip>
            ) : showRecommended && option.recommended ? (
              <StatusChip tone="neutral">Recommended</StatusChip>
            ) : null}
            {isDefault ? (
              <StatusChip tone="neutral">Answers by default</StatusChip>
            ) : null}
          </span>
          <span className="text-pretty font-sans text-body leading-5 text-muted-foreground">
            {option.summary}
          </span>
          <span className="text-xs leading-4 text-ink-faint">
            {throughSignIn && option.via
              ? `Uses ${option.via.plan}, through your ${option.via.title} sign-in`
              : option.runs}
          </span>
        </label>
      </div>
      {keyField}
    </div>
  )
}
