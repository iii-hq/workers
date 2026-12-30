import { ChevronRight } from '@iii-workers/icons'
import { use, useState } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import { Pressable } from '@/components/ui/Pressable'
import { formatBinding } from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import { TOGGLE_FAST_BINDING } from '../../../speed'
import { DockedPickerContext } from '../../docked-context'
import type { ColumnControl } from '../../effort-controls'
import { selectableProviderOptionChoices } from '../../lib/model-options'
import type { TraitsSelection } from '../../traits'
import type { PickerLook } from '../look'

/** What stands under the levels; everything else is one step further in. */
const AT_ONCE = ['contextWindow', 'serviceTier', 'fastMode']
const NAMES: Record<string, string> = {
  contextWindow: 'Context',
  fastMode: 'Fast',
}
const nameOf = ({ descriptor }: ColumnControl) =>
  NAMES[descriptor.id] ?? descriptor.label

const LINE = 'flex min-h-8 items-center justify-between gap-3 text-sm'
/** More words than this don't stand side by side. */
const SIDE_BY_SIDE = 3

export const Options: PickerLook['Options'] = ({
  controls,
  traits,
  tabStop,
  underLevels,
}) => {
  const [isOpen, setIsOpen] = useState(false)
  const isAtOnce = ({ descriptor }: ColumnControl) =>
    !underLevels || AT_ONCE.includes(descriptor.id)
  // A model with one context size has nothing to choose there.
  const shown = controls.filter(
    ({ kind, descriptor }) =>
      kind === 'boolean' ||
      selectableProviderOptionChoices(descriptor).length > 1,
  )
  const first = shown.filter(isAtOnce)
  const more = shown.filter((control) => !isAtOnce(control))
  // What is on in there is said outside too.
  const on = more
    .filter(
      ({ kind, descriptor }) =>
        kind === 'boolean' && descriptor.currentValue === true,
    )
    .map(nameOf)
  if (shown.length === 0) return null
  return (
    <div className="mt-2.5 flex flex-col border-t border-edge pt-1.5">
      {first.map((control, index) => (
        <Option
          key={control.descriptor.id}
          control={control}
          traits={traits}
          tabStop={tabStop && index === 0}
        />
      ))}
      {/* No button: in a chat that can't be changed now it opens as well. */}
      {more.length > 0 ? (
        <details open={isOpen}>
          {/* biome-ignore lint/a11y/noStaticElementInteractions: a summary is there to be pressed */}
          <summary
            data-effort-row
            tabIndex={tabStop && first.length === 0 ? 0 : -1}
            onClick={(event) => {
              event.preventDefault()
              setIsOpen(!isOpen)
            }}
            className={cn(
              LINE,
              'cursor-pointer list-none rounded-md text-ink-faint outline-none hover:text-ink focus-visible:text-ink focus-visible:ring-2 focus-visible:ring-ring/50 [&::-webkit-details-marker]:hidden',
            )}
          >
            <span className="flex items-center gap-1.5">
              More options
              <ChevronRight
                aria-hidden
                className={cn('size-4', isOpen && 'rotate-90')}
              />
            </span>
            {isOpen ? null : <span>{on.join(', ')}</span>}
          </summary>
          {isOpen
            ? more.map((control) => (
                <Option
                  key={control.descriptor.id}
                  control={control}
                  traits={traits}
                  tabStop={false}
                />
              ))
            : null}
        </details>
      ) : null}
    </div>
  )
}

function Option({
  control,
  traits,
  tabStop,
}: {
  control: ColumnControl
  traits: TraitsSelection
  tabStop: boolean
}) {
  // A fieldset turns off buttons, but a switch is none.
  const { disabled } = use(DockedPickerContext)
  const { descriptor } = control
  const name = nameOf(control)
  if (control.kind === 'boolean')
    return (
      // biome-ignore lint/a11y/noLabelWithoutControl: the switch inside is its control
      <label className={cn(LINE, 'cursor-pointer font-medium text-ink')}>
        {name}
        {descriptor.id === 'fastMode' ? (
          <span
            aria-hidden
            className="ml-auto font-normal tracking-wide text-ink-faint pointer-coarse:hidden"
          >
            {formatBinding(TOGGLE_FAST_BINDING).join('')}
          </span>
        ) : null}
        <Switch
          checked={control.descriptor.currentValue === true}
          disabled={disabled}
          aria-label={descriptor.label}
          data-effort-row
          tabIndex={tabStop ? 0 : -1}
          onCheckedChange={(next) => traits.changeBoolean(descriptor.id, next)}
        />
      </label>
    )
  const choices = selectableProviderOptionChoices(control.descriptor)
  const value = traits.selectValue(control.descriptor)
  const pick = (next: string) => {
    if (next !== value) traits.changeSelect(control.descriptor, next)
  }
  return (
    <div className={LINE}>
      <span className="font-medium text-ink">{name}</span>
      {choices.length <= SIDE_BY_SIDE ? (
        <div
          role="radiogroup"
          aria-label={descriptor.label}
          data-option-values
          className="flex rounded-md bg-surface-hover p-0.5"
          onKeyDown={(event) => {
            const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key]
            if (!step) return
            const all = [
              ...event.currentTarget.querySelectorAll<HTMLElement>(
                '[role="radio"]',
              ),
            ]
            const next = all[all.indexOf(event.target as HTMLElement) + step]
            if (!next && step < 0) return
            event.preventDefault()
            event.stopPropagation()
            next?.focus()
          }}
        >
          {choices.map((choice) => {
            const isChosen = choice.id === value
            return (
              <Pressable
                key={choice.id}
                type="button"
                role="radio"
                aria-checked={isChosen}
                data-effort-row={isChosen || undefined}
                tabIndex={tabStop && isChosen ? 0 : -1}
                title={choice.description}
                onClick={() => pick(choice.id)}
                className={cn(
                  'h-6 cursor-pointer rounded-sm px-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 pointer-coarse:h-9',
                  isChosen
                    ? 'bg-surface-selected font-medium text-ink'
                    : 'text-ink-faint hover:text-ink',
                )}
              >
                {choice.label}
              </Pressable>
            )
          })}
        </div>
      ) : (
        <Select
          value={value}
          items={choices.map(({ id, label }) => ({ value: id, label }))}
          disabled={disabled}
          onValueChange={(next) => {
            if (typeof next === 'string') pick(next)
          }}
        >
          <SelectTrigger
            aria-label={descriptor.label}
            data-effort-row
            tabIndex={tabStop ? 0 : -1}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end" data-model-picker-option-menu>
            {choices.map((choice) => (
              <SelectItem key={choice.id} value={choice.id}>
                {choice.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
    </div>
  )
}
