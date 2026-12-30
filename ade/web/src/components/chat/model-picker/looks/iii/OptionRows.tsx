/**
 * The rows under the effort levels: any other option of the model, its values
 * side by side, or in a menu where they need more room.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import {
  ChevronRight as ChevronRightIcon,
  Eye,
  Layers,
  SlidersHorizontal,
  Workflow,
  Zap,
} from '@iii-workers/icons'
import {
  type ComponentProps,
  type KeyboardEvent,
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
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { DockedPickerContext } from '../../docked-context'
import type { ColumnControl, SelectDescriptor } from '../../effort-controls'
import { selectableProviderOptionChoices } from '../../lib/model-options'
import type { ProviderOptionDescriptor } from '../../lib/types'
import { RowTooltip } from '../../RowTooltip'
import type { TraitsSelection } from '../../traits'
import type { PickerLook } from '../look'

export const COLUMN_ROW =
  'flex h-8 w-full shrink-0 cursor-pointer items-center gap-2 rounded-sm px-2 text-left text-sm text-ink/75 outline-none hover:text-ink focus-visible:bg-ink/8 focus-visible:text-ink disabled:cursor-not-allowed disabled:text-ink-disabled pointer-coarse:min-h-11'

/** The options most models have, in one word beside their sign. */
const KNOWN: Record<string, { name: string; icon: typeof Layers }> = {
  contextWindow: { name: 'Context', icon: Layers },
  thinking: { name: 'Thinking', icon: Eye },
  serviceTier: { name: 'Speed', icon: Zap },
  fastMode: { name: 'Speed', icon: Zap },
  ultracode: { name: 'Ultracode', icon: Workflow },
}

const nameOf = (
  { id, label }: ProviderOptionDescriptor,
  controls: ReadonlyArray<ColumnControl>,
) =>
  // Beside a list of speeds it keeps its own name.
  id === 'fastMode' &&
  controls.some(({ descriptor }) => descriptor.id === 'serviceTier')
    ? label
    : (KNOWN[id]?.name ?? label)

function OptionName({ id, name }: { id: string; name: string }) {
  const Icon = KNOWN[id]?.icon ?? SlidersHorizontal
  return (
    <>
      <Icon aria-hidden className="size-4 shrink-0" />
      <span dir="auto" className="min-w-14 truncate text-xs">
        {name}
      </span>
    </>
  )
}

interface OptionValue {
  id: string
  label: string
  description?: string
  chosen: boolean
  onPick: () => void
}

/** Beside a name, this many letters stand in one row. */
const ROOM = 22
const SHORTEST_NAME = 10

/** Two values side by side, where they fit; the rest opens as a list. */
function valuesOf(
  control: ColumnControl,
  traits: TraitsSelection,
  name: string,
): OptionValue[] | null {
  const { descriptor } = control
  if (control.kind === 'boolean') {
    const words =
      descriptor.id === 'fastMode' ? ['Standard', 'Fast'] : ['Off', 'On']
    return [false, true].map((value) => ({
      id: String(value),
      label: words[Number(value)] ?? '',
      chosen: (control.descriptor.currentValue === true) === value,
      onPick: () => traits.changeBoolean(descriptor.id, value),
    }))
  }
  const choices = selectableProviderOptionChoices(control.descriptor)
  const letters = choices.reduce((sum, { label }) => sum + label.length, 0)
  if (
    choices.length !== 2 ||
    Math.max(name.length, SHORTEST_NAME) + letters > ROOM
  )
    return null
  const value = traits.selectValue(control.descriptor)
  return choices.map((choice) => ({
    id: choice.id,
    label: choice.label,
    ...(choice.description ? { description: choice.description } : {}),
    chosen: choice.id === value,
    onPick: () => traits.changeSelect(control.descriptor, choice.id),
  }))
}

/** At the foot, so that they stay where they are beside a model with fewer levels. */
export const Options: PickerLook['Options'] = ({
  controls,
  traits,
  tabStop,
}) => (
  <div className="mt-auto flex flex-col pt-2">
    {controls.map((control, index) => {
      const name = nameOf(control.descriptor, controls)
      const row = { name, traits, tabStop: tabStop && index === 0 }
      const values = valuesOf(control, traits, name)
      if (values)
        return (
          <OptionValuesRow
            key={control.descriptor.id}
            descriptor={control.descriptor}
            name={name}
            values={values}
            tabStop={row.tabStop}
          />
        )
      return control.kind === 'select' ? (
        <OptionMenuRow
          key={control.descriptor.id}
          descriptor={control.descriptor}
          {...row}
        />
      ) : null
    })}
  </div>
)

/** Left and Right move between the values, and Left from the first goes on out. */
function moveBetweenValues(event: KeyboardEvent<HTMLElement>) {
  const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key]
  if (!step || event.altKey || event.ctrlKey || event.metaKey) return
  const values = [
    ...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]'),
  ]
  const next = values[values.indexOf(event.target as HTMLElement) + step]
  if (!next && step < 0) return
  event.preventDefault()
  event.stopPropagation()
  next?.focus()
}

function OptionValuesRow({
  descriptor,
  name,
  values,
  tabStop,
}: {
  descriptor: ProviderOptionDescriptor
  name: string
  values: OptionValue[]
  tabStop: boolean
}) {
  const stop = Math.max(
    0,
    values.findIndex((value) => value.chosen),
  )
  return (
    <div className={cn(COLUMN_ROW, 'cursor-default hover:text-ink/75')}>
      <OptionName id={descriptor.id} name={name} />
      <div
        role="radiogroup"
        aria-label={descriptor.label}
        data-option-values
        className="-mx-1 flex shrink-0 gap-1 pointer-coarse:self-stretch"
        onKeyDown={moveBetweenValues}
      >
        {values.map((value, index) => {
          const own = {
            type: 'button',
            role: 'radio',
            'aria-checked': value.chosen,
            tabIndex: tabStop && index === stop ? 0 : -1,
            // Up and Down come to the chosen one.
            'data-effort-row': index === stop || undefined,
            className: cn(
              'h-6 cursor-pointer rounded-sm px-1 text-sm outline-none hover:text-ink focus-visible:bg-ink/8 disabled:cursor-not-allowed disabled:text-ink-disabled pointer-coarse:h-auto',
              value.chosen ? 'font-medium text-ink' : 'text-ink/75',
            ),
            onClick: value.onPick,
          } as const
          return value.description ? (
            <RowTooltip
              key={value.id}
              render={<Pressable {...own} />}
              label={value.description}
            >
              {value.label}
            </RowTooltip>
          ) : (
            <Pressable key={value.id} {...own}>
              {value.label}
            </Pressable>
          )
        })}
      </div>
    </div>
  )
}

function MenuRow(props: ComponentProps<typeof Pressable>) {
  return (
    <Pressable
      {...props}
      className={cn(COLUMN_ROW, 'data-popup-open:text-ink')}
    />
  )
}

/**
 * One select besides reasoning, such as an agent's session mode. It names the current choice and
 * opens the rest beside the column, so any number of options leaves the levels in place.
 */
function OptionMenuRow(props: {
  descriptor: SelectDescriptor
  name: string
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
          <MenuRow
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
        <OptionName id={descriptor.id} name={props.name} />
        <span className="min-w-0 truncate font-medium text-ink in-disabled:text-ink-disabled">
          {current}
        </span>
        <ChevronRightIcon aria-hidden className="size-4 shrink-0" />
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
