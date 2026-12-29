/**
 * The rows under the effort levels: any other option of the model, a list with
 * its choices in a menu, a switch in place.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { ChevronRight as ChevronRightIcon } from '@iii-workers/icons'
import {
  type ComponentProps,
  use,
  useRef,
  useState,
} from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Switch } from '@/components/shadcn/switch'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { BooleanDescriptor, SelectDescriptor } from '../../effort-controls'
import { DockedPickerContext } from '../../docked-context'
import { selectableProviderOptionChoices } from '../../lib/model-options'
import type { TraitsSelection } from '../../traits'
import type { PickerLook } from '../look'

export const COLUMN_ROW =
  'flex h-8 w-full shrink-0 cursor-pointer items-center gap-2 rounded-sm px-2 text-left text-sm text-foreground outline-none hover:bg-surface-hover focus-visible:bg-surface-hover disabled:cursor-not-allowed disabled:opacity-64'

const OPTION_ROW = cn(COLUMN_ROW, 'h-auto py-1')

function OptionRow(props: ComponentProps<typeof Pressable>) {
  return (
    <Pressable
      {...props}
      className={cn(OPTION_ROW, 'data-popup-open:bg-surface-hover')}
    />
  )
}

/** An option's name over its current value. */
function OptionRowText(props: { label: string; value: string }) {
  return (
    <span className="flex min-w-0 flex-1 flex-col">
      <span className="truncate text-muted-foreground text-xs">
        {props.label}
      </span>
      <span className="truncate">{props.value}</span>
    </span>
  )
}

/**
 * One select besides reasoning, such as an agent's session mode. It names the current choice and
 * opens the rest beside the column, so any number of options leaves the levels in place.
 */
function OptionMenuRow(props: {
  descriptor: SelectDescriptor
  traits: TraitsSelection
  /** Holds the column's tab stop when the model has no levels. */
  tabStop: boolean
}) {
  const { descriptor, traits } = props
  // The fieldset stops the row, not a menu that is open already: that closes,
  // and stays closed when the options can be changed again.
  const { disabled } = use(DockedPickerContext)
  const [open, setOpen] = useState(false)
  if (disabled && open) setOpen(false)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const popupRef = useRef<HTMLDivElement>(null)
  const choices = selectableProviderOptionChoices(descriptor)
  const value = traits.selectValue(descriptor)
  const current = choices.find((choice) => choice.id === value)?.label ?? ''
  return (
    <DropdownMenu
      open={open}
      // A modal menu would cover the picker, so the next click there would only close it.
      modal={false}
      onOpenChange={setOpen}
      onOpenChangeComplete={(isOpen) => {
        if (!isOpen) return
        const checked = popupRef.current?.querySelector<HTMLElement>(
          '[role="menuitemradio"][aria-checked="true"]',
        )
        checked?.focus({ preventScroll: true })
        checked?.scrollIntoView({ block: 'nearest' })
      }}
    >
      {/* No hover opening: an opened menu takes focus, which would steal typing from search. */}
      <DropdownMenuTrigger
        render={
          <OptionRow
            ref={triggerRef}
            data-effort-row
            tabIndex={props.tabStop ? 0 : -1}
            aria-label={`${descriptor.label}: ${current}`}
            onKeyDown={(event) => {
              if (event.key !== 'ArrowRight') return
              event.preventDefault()
              event.stopPropagation()
              setOpen(true)
            }}
          />
        }
      >
        <OptionRowText label={descriptor.label} value={current} />
        <ChevronRightIcon
          aria-hidden="true"
          className="-me-1 size-3.5 shrink-0 text-muted-foreground"
        />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        ref={popupRef}
        side="right"
        align="start"
        sideOffset={6}
        // A full-width column on phones leaves no room beside it, so fall below or above.
        collisionAvoidance={{ fallbackAxisSide: 'end' }}
        className="max-w-72"
        data-model-picker-option-menu
        onBlur={(event) => {
          // Base UI skips focus-out dismissal when a shortcut moves focus programmatically.
          // Check the positioner, not the popup, so Tab through its focus guards still works.
          const container =
            event.currentTarget.parentElement ?? event.currentTarget
          if (
            event.relatedTarget instanceof Node &&
            !container.contains(event.relatedTarget) &&
            !triggerRef.current?.contains(event.relatedTarget)
          ) {
            setOpen(false)
          }
        }}
        onKeyDown={(event) => {
          if (event.key !== 'ArrowLeft') return
          event.preventDefault()
          event.stopPropagation()
          setOpen(false)
        }}
      >
        <DropdownMenuRadioGroup
          aria-label={descriptor.label}
          value={value}
          onValueChange={(next: string) => {
            if (next !== value) traits.changeSelect(descriptor, next)
          }}
        >
          {choices.map((choice) => (
            <DropdownMenuRadioItem
              key={choice.id}
              value={choice.id}
              closeOnClick
            >
              <span className="flex items-center gap-3">
                <span className="flex min-w-0 flex-1 flex-col">
                  <span dir="auto" className="truncate">
                    {choice.label}
                  </span>
                  {choice.description ? (
                    <span
                      dir="auto"
                      className="line-clamp-2 text-muted-foreground text-xs"
                    >
                      {choice.description}
                    </span>
                  ) : null}
                </span>
                {choice.isDefault ? (
                  <span className="text-muted-foreground/70 text-xs">
                    {'Default'}
                  </span>
                ) : null}
              </span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** A two-state option toggles in place; a menu would add a click for nothing. */
function OptionSwitchRow(props: {
  descriptor: BooleanDescriptor
  traits: TraitsSelection
  tabStop: boolean
}) {
  const { descriptor, traits } = props
  // A fieldset turns off buttons, but this switch is none.
  const { disabled } = use(DockedPickerContext)
  const checked = descriptor.currentValue === true
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the switch inside is its control
    <label className={cn(OPTION_ROW, 'has-focus-visible:bg-surface-hover')}>
      <OptionRowText label={descriptor.label} value={checked ? 'On' : 'Off'} />
      <Switch
        checked={checked}
        disabled={disabled}
        onCheckedChange={(next) => traits.changeBoolean(descriptor.id, next)}
        aria-label={descriptor.label}
        data-effort-row
        tabIndex={props.tabStop ? 0 : -1}
      />
    </label>
  )
}

export const Options: PickerLook['Options'] = ({
  controls,
  traits,
  tabStop,
  underLevels,
}) => (
  <div
    className={cn(
      'flex flex-col gap-0.5',
      underLevels && 'mt-1 border-t border-border/70 pt-1',
    )}
  >
    {controls.map((control, index) =>
      control.kind === 'boolean' ? (
        <OptionSwitchRow
          key={control.descriptor.id}
          descriptor={control.descriptor}
          traits={traits}
          tabStop={tabStop && index === 0}
        />
      ) : (
        <OptionMenuRow
          key={control.descriptor.id}
          descriptor={control.descriptor}
          traits={traits}
          tabStop={tabStop && index === 0}
        />
      ),
    )}
  </div>
)
