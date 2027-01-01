import { useEffect, useId, useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import { ThumbButton } from '@/components/ui/ThumbButton'
import type { RequestMark } from '@/lib/backend/ask-entries'
import type { AlwaysOption } from './needs-you'
import { RequestMarks } from './RequestCard'
import { useArmed } from './use-armed'

// viewport: phone chrome — the stacked buttons of the phone sheet vs a row in
// the popover; see viewport-breakpoint-conformance.test.ts.

/** The thing that stops asking, and where that holds. */
function GrantRule({ rule, plain }: { rule: string; plain?: string }) {
  return (
    <div className="flex flex-col gap-0.5 rounded-lg border border-edge bg-background px-3 py-2.5">
      <span
        data-grant-rule=""
        className="font-geist-mono text-sm wrap-anywhere text-ink"
      >
        {rule}
      </span>
      {plain ? (
        <span className="text-body wrap-anywhere text-ink-faint">{plain}</span>
      ) : null}
    </div>
  )
}

/**
 * "Always…": a sheet on a phone, a popover beside a pointer. It says exactly
 * what runs without asking from then on and for how long, and nothing is
 * allowed before its own button is pressed. The narrowest choice is picked to
 * begin with.
 */
export function AlwaysPopover({
  requestKey,
  lead,
  options,
  marks,
  title = 'Always allow',
  trigger,
  disabled,
  onConfirm,
  className,
}: {
  requestKey: string
  /** Said before the rule: "Claude Code stops asking for this:". */
  lead: string
  options: readonly AlwaysOption[]
  marks: readonly RequestMark[]
  title?: string
  trigger: string
  disabled?: boolean
  onConfirm: (value: string) => void
  className?: string
}) {
  const [open, setOpen] = useState(false)
  const [value, setValue] = useState(options[0]?.value ?? '')
  const option = options.find((choice) => choice.value === value) ?? options[0]
  const { armed, guard, press } = useArmed(open ? requestKey : null)
  const whereId = useId()
  // What is agreed to is the request it was opened on.
  // biome-ignore lint/correctness/useExhaustiveDependencies: another request closes it.
  useEffect(() => {
    setOpen(false)
    setValue(options[0]?.value ?? '')
  }, [requestKey])
  if (!option) return null
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <ThumbButton
            variant="muted"
            disabled={disabled}
            data-message-action="always-allow"
            className={className}
          />
        }
      >
        {trigger}
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="end"
        sideOffset={8}
        className="w-96"
        {...press}
      >
        <div className="flex flex-col gap-3 p-1.5">
          <PopoverTitle>
            <span className="text-lg font-semibold sm:text-base">{title}</span>
          </PopoverTitle>
          <p className="text-sm text-ink-faint">{lead}</p>
          <GrantRule rule={option.rule} plain={option.plain} />
          <RequestMarks
            marks={marks.filter((mark) => mark.tone !== 'info')}
            className="px-0"
          />
          <p id={whereId} className="text-body text-ink-faint">
            Where
          </p>
          {options.length > 1 ? (
            <RadioGroup
              aria-labelledby={whereId}
              value={option.value}
              onValueChange={(next) => setValue(String(next))}
            >
              {options.map((choice) => (
                // biome-ignore lint/a11y/noLabelWithoutControl: the radio is inside it.
                <label
                  key={choice.value}
                  className="flex min-h-11 cursor-pointer items-start gap-3 py-1"
                >
                  <RadioGroupItem value={choice.value} className="mt-0.5" />
                  <Where option={choice} />
                </label>
              ))}
            </RadioGroup>
          ) : (
            <Where option={option} />
          )}
          <div className="flex flex-col gap-2 pt-1 sm:flex-row-reverse">
            <ThumbButton
              data-message-action="confirm-always"
              aria-disabled={!armed}
              className="sm:flex-1"
              onClick={guard(() => {
                setOpen(false)
                onConfirm(option.value)
              })}
            >
              {option.action}
            </ThumbButton>
            <ThumbButton variant="secondary" onClick={() => setOpen(false)}>
              Cancel
            </ThumbButton>
          </div>
        </div>
      </PopoverContent>
    </Popover>
  )
}

function Where({ option }: { option: AlwaysOption }) {
  return (
    <span className="flex min-w-0 flex-col">
      <span className="text-sm font-medium text-ink">{option.where}</span>
      <span className="text-body text-pretty text-ink-faint">
        {option.note}
      </span>
    </span>
  )
}
