import { Check } from '@iii-workers/icons'
import { Pressable } from '@/components/ui/Pressable'
import type { WizardStepId } from '@/lib/onboarding/open'
import { cn } from '@/lib/utils'

export interface StepperStep {
  id: WizardStepId
  title: string
  /** One short line under the title, shown in the vertical rail. */
  description?: string
  optional?: boolean
}

/**
 * Setup's progress, in the dialog's left rail: a numbered dot per step, its
 * title and a line under it, joined by a hairline that fills as steps
 * complete. Finished steps carry a check and, while setup is still in
 * progress, go back to that step on click; the current one — the last
 * included — is marked current (`aria-current="step"`, its number in a
 * ringed dot), never done; the ones ahead are plain text, so the tab order
 * only ever stops on something that does something. (A phone has no rail:
 * its header says "Step 2 of 5 · Models" and goes back a step.)
 */
export function Stepper({
  steps,
  current,
  reachable,
  onSelect,
  className,
}: {
  steps: readonly StepperStep[]
  current: WizardStepId
  /** Steps the person may jump back to. */
  reachable: ReadonlySet<WizardStepId>
  onSelect: (step: WizardStepId) => void
  className?: string
}) {
  const index = steps.findIndex((step) => step.id === current)
  return (
    <ol aria-label="Setup steps" className={cn('flex flex-col', className)}>
      {steps.map((step, position) => {
        const isCurrent = position === index
        const last = position === steps.length - 1
        // Done means behind the current step; the current one, the last
        // included, is current until setup moves past it.
        const done = position < index
        const clickable = reachable.has(step.id) && !isCurrent
        const content = (
          <>
            <span
              aria-hidden
              className={cn(
                'relative z-10 flex size-6 shrink-0 items-center justify-center rounded-full border text-xs font-semibold tabular-nums transition-[background-color,border-color,color,box-shadow] duration-200 ease-[var(--motion-ease-standard)]',
                done
                  ? 'border-primary bg-primary text-primary-foreground'
                  : isCurrent
                    ? 'border-input bg-card text-ink ring-[3px] ring-ink/10 '
                    : 'border-input bg-card text-muted-foreground  ',
                clickable && 'group-hover:border-input',
              )}
            >
              <span
                className={cn(
                  'absolute transition-[opacity,transform,filter] duration-200 ease-[var(--motion-ease-standard)] motion-reduce:transition-none',
                  done
                    ? 'scale-25 opacity-0 blur-[4px]'
                    : 'scale-100 opacity-100',
                )}
              >
                {position + 1}
              </span>
              <Check
                className={cn(
                  'absolute size-4 transition-[opacity,transform,filter] duration-200 ease-[var(--motion-ease-standard)] motion-reduce:transition-none',
                  done
                    ? 'scale-100 opacity-100'
                    : 'scale-25 opacity-0 blur-[4px]',
                )}
                strokeWidth={2.5}
              />
            </span>
            <span className="mt-0.5 flex min-w-0 flex-col gap-px">
              <span
                className={cn(
                  'text-sm font-medium leading-5',
                  done || isCurrent ? 'text-ink' : 'text-muted-foreground ',
                  clickable && 'group-hover:text-ink',
                )}
              >
                {step.title}
                {step.optional ? (
                  <span className="ml-1 text-xs font-normal text-muted-foreground">
                    optional
                  </span>
                ) : null}
                <span className="sr-only">
                  {done ? ', completed' : isCurrent ? ', current step' : ''}
                </span>
              </span>
              {step.description ? (
                <span className="truncate text-body leading-4 text-muted-foreground">
                  {step.description}
                </span>
              ) : null}
            </span>
          </>
        )
        // In the rail the dot sits at the row's top edge, so the connector
        // can run from one dot's bottom edge to the next dot's top edge.
        const itemClass = 'flex w-full min-w-0 shrink-0 items-start gap-2.5'
        return (
          <li
            key={step.id}
            className={cn('relative flex min-w-0 flex-col', !last && 'pb-5')}
          >
            {clickable ? (
              <Pressable
                onClick={() => onSelect(step.id)}
                className={cn(
                  itemClass,
                  'group -mx-2 -my-1 w-[calc(100%+16px)] rounded-md px-2 py-1 text-left font-sans transition-colors duration-150 hover:bg-surface-hover focus-visible:ring-offset-2 focus-visible:ring-offset-background',
                )}
              >
                {content}
              </Pressable>
            ) : (
              <span
                aria-current={isCurrent ? 'step' : undefined}
                className={itemClass}
              >
                {content}
              </span>
            )}
            {!last ? (
              <span
                aria-hidden
                className="absolute top-6 bottom-0 left-[11.5px] w-px overflow-hidden rounded-full bg-surface-selected"
              >
                <span
                  className={cn(
                    'absolute inset-0 origin-top bg-ink transition-transform duration-300 ease-[var(--motion-ease-standard)] motion-reduce:transition-none',
                    position < index ? 'scale-100' : 'scale-y-0',
                  )}
                />
              </span>
            ) : null}
          </li>
        )
      })}
    </ol>
  )
}
