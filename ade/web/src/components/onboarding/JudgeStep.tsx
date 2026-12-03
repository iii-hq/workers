import type { LucideIcon } from 'lucide-react'
import {
  Cloud,
  Cpu,
  LoaderCircle,
  MousePointerClick,
  SearchCode,
  Wrench,
} from 'lucide-react'
import type * as React from 'react'
import { useId, useState } from 'react'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { judgeMark } from '@/lib/judge-marks'
import {
  JUDGE_OPTIONS,
  JUDGE_USES,
  type JudgeOption,
  type JudgeUseId,
} from '@/lib/onboarding/catalog'
import {
  type JudgeSelection,
  judgePlan,
  type KeyInput,
} from '@/lib/onboarding/plan'
import { cn } from '@/lib/utils'
import { Button, Checkbox } from './controls'
import {
  defaultKeyInput,
  EngineLog,
  KeyField,
  keyInputReady,
  Section,
  StatusChip,
  StepHeader,
  StepLayout,
  type StepPosition,
  stepEyebrow,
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
  const busy = running !== null

  // Running strategies start checked; on a fresh setup, the recommended one.
  const checked = (option: JudgeOption) =>
    drafts.get(option.id) ??
    (anyInstalled ? installed(option) : option.recommended === true)
  // Running without a key (Jev comes in with the hub): it still needs one.
  const keyless = (option: JudgeOption) =>
    installed(option) && snapshot.judgeKeyless.has(option.id)
  const needsKey = (option: JudgeOption) =>
    option.envVar !== undefined && (!installed(option) || keyless(option))
  const keyFor = (option: JudgeOption) => {
    if (!needsKey(option)) return undefined
    const detection =
      snapshot.detections?.find((entry) => entry.name === option.envVar) ?? null
    return keys.get(option.id) ?? defaultKeyInput(detection)
  }

  const chosen = JUDGE_OPTIONS.filter(checked)
  const current = snapshot.judgeProvider
  const primary =
    chosen.find((option) => option.id === current) ?? chosen[0] ?? null
  const ordered = primary
    ? [primary, ...chosen.filter((option) => option !== primary)]
    : []
  const selections: JudgeSelection[] = ordered.map((option) => ({
    option,
    key: keyFor(option),
  }))
  const removals = JUDGE_OPTIONS.filter(
    (option) => installed(option) && !checked(option),
  )
  const plan = judgePlan(selections, snapshot.installed, {
    removals,
    currentDefault: current,
  })
  const incomplete = selections.some(
    ({ option, key }) => needsKey(option) && !keyInputReady(key),
  )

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
          <span className="flex items-center gap-2">
            {plan.length === 0 ? (
              <Button onClick={() => onNext(ordered)} disabled={busy}>
                {ordered.length > 0 ? 'Continue' : 'Skip'}
              </Button>
            ) : (
              <>
                {!anyInstalled ? (
                  <Button
                    variant="ghost"
                    onClick={() => onNext([])}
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
                      : 'Set up Judge'}
                </Button>
              </>
            )}
          </span>
        </>
      }
    >
      <StepHeader
        eyebrow={stepEyebrow(position, true)}
        title="Add a judge"
        lead="A small, fast model that takes the harness's little decisions off your main model's plate."
      />

      <ul
        aria-label="What Judge does"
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
                {group.label}
              </p>
              {JUDGE_OPTIONS.filter(group.includes).map((option) => (
                <JudgeRow
                  key={option.id}
                  option={option}
                  checked={checked(option)}
                  running={installed(option)}
                  keyless={keyless(option)}
                  isDefault={primary === option && chosen.length > 1}
                  showRecommended={!anyInstalled}
                  disabled={busy}
                  onToggle={(next) =>
                    setDrafts((current) =>
                      new Map(current).set(option.id, next),
                    )
                  }
                  keyField={
                    checked(option) && option.envVar && needsKey(option) ? (
                      <KeyField
                        envVar={option.envVar}
                        detection={
                          snapshot.detections?.find(
                            (entry) => entry.name === option.envVar,
                          ) ?? null
                        }
                        value={keyFor(option)}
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
          Without Judge, function search falls back to keyword matching and a
          broken function call goes back to the main model.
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
      className={cn(
        'flex flex-col rounded-xl border transition-colors duration-(--motion-duration-control) ease-(--motion-ease-standard)',
        checked ? 'border-input bg-muted  ' : 'border-border bg-card  ',
        !disabled && !checked && 'hover:bg-muted',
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
              <StatusChip tone="warn">Needs a key</StatusChip>
            ) : running ? (
              <StatusChip tone="ok">Running</StatusChip>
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
            {option.runs}
          </span>
        </label>
      </div>
      {keyField}
    </div>
  )
}
