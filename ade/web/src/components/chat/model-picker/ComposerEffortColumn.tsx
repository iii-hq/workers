/**
 * The picker's right column: the model's levels, then its other options.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type KeyboardEvent, use } from 'react'
import { levelNote } from '@/lib/level-notes'
import { usePickerLook } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'
import { DockedPickerContext } from './docked-context'
import { levelBars } from './EffortGlyph'
import type { ColumnControl } from './effort-controls'
import { selectableProviderOptionChoices } from './lib/model-options'
import { LOOKS } from './looks'
import {
  getTraitsSectionVisibility,
  type TraitsSelection,
  type TraitsSelectionInput,
  traitsSelection,
  ULTRATHINK_IN_BODY_NOTE,
} from './traits'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** The Latin letter of a key on a layout without them (Russian, Greek, Hebrew). */
const latinKey = (event: globalThis.KeyboardEvent) =>
  /^[\p{L}\p{M}]+$/u.test(event.key) && !/\p{Script=Latin}/u.test(event.key)
    ? (event.code.match(/^Key([A-Z])$/)?.[1]?.toLowerCase() ?? event.key)
    : event.key

function moveBetweenRows(event: KeyboardEvent<HTMLElement>) {
  const arrow = event.key === 'ArrowDown' || event.key === 'ArrowUp'
  if (
    !arrow &&
    (event.key.length !== 1 ||
      event.key.trim() === '' ||
      event.ctrlKey ||
      event.altKey ||
      event.metaKey ||
      event.nativeEvent.isComposing)
  )
    return
  // An option's side menu is a React child here, but it moves through its own items.
  if (!event.currentTarget.contains(event.target as Node)) return
  const rows = Array.from(
    event.currentTarget.querySelectorAll<HTMLButtonElement>(
      '[data-effort-row]:not(:disabled)',
    ),
  )
  const focused = event.currentTarget.ownerDocument.activeElement
  // Any value of an option stands for its row.
  const values = focused?.closest('[data-option-values]')
  const index = rows.findIndex(
    (row) => row === focused || values?.contains(row),
  )
  const nextLevel = (key: string) =>
    [...rows.slice(index + 1), ...rows.slice(0, index + 1)].find((row) =>
      row.dataset.effortLevel?.toLowerCase().startsWith(key.toLowerCase()),
    )
  // The typed letter goes first, so a translated level is found by its own first letter.
  const next = arrow
    ? rows[
        Math.min(
          rows.length - 1,
          Math.max(0, index + (event.key === 'ArrowDown' ? 1 : -1)),
        )
      ]
    : (nextLevel(event.key) ?? nextLevel(latinKey(event.nativeEvent)))
  if (!next) return
  event.preventDefault()
  event.stopPropagation()
  next.focus()
  next.scrollIntoView({ block: 'nearest' })
}

function EffortLevels(props: { traits: TraitsSelectionInput }) {
  const { classes, controlsOf, Options } = LOOKS[usePickerLook()]
  const traits = traitsSelection(props.traits)
  const { effort, others } = controlsOf(
    traits.selectDescriptors,
    traits.booleanDescriptors,
  )
  if (traits.modelIsUnavailable) {
    return (
      <>
        {traits.descriptors.map((descriptor) => {
          const value = traits.currentLabel(descriptor)
          return value ? (
            <div key={descriptor.id} className="px-2 pb-1.5 text-xs">
              <div className="pt-1.5 pb-1 text-ink-faint">
                {descriptor.label}
              </div>
              <div className="text-muted-foreground/80">{value}</div>
            </div>
          ) : null
        })}
      </>
    )
  }
  if (!effort && others.length === 0) return <NoEffortRow />
  // Ultrathink in the prompt locks the levels; the first option then holds the tab stop.
  const locked =
    effort?.descriptor.id === traits.primarySelectDescriptor?.id &&
    traits.ultrathinkInBodyText
  return (
    <>
      {effort ? (
        <div
          role="radiogroup"
          aria-label={effort.descriptor.label}
          className={classes.levels}
        >
          <Levels control={effort} traits={traits} locked={locked} />
        </div>
      ) : null}
      {others.length > 0 ? (
        <Options
          controls={others}
          traits={traits}
          tabStop={!effort || locked}
          underLevels={effort !== null}
        />
      ) : null}
    </>
  )
}

function Levels(props: {
  control: ColumnControl
  traits: TraitsSelection
  locked: boolean
}) {
  const { LevelRow } = LOOKS[usePickerLook()]
  const { control, traits, locked } = props
  if (control.kind === 'boolean') {
    const { descriptor } = control
    const current = descriptor.currentValue === true
    return ([true, false] as const).map((value) => (
      <LevelRow
        key={String(value)}
        label={value ? 'On' : 'Off'}
        selected={current === value}
        tabStop={current === value}
        onPick={() => traits.changeBoolean(descriptor.id, value)}
      />
    ))
  }
  const { descriptor } = control
  const value = traits.selectValue(descriptor)
  const choices = selectableProviderOptionChoices(descriptor)
  // An "Ultrathink:" prefix selects a level the column does not offer.
  const shown = choices.some((option) => option.id === value)
  const bars = levelBars(descriptor)
  return (
    <>
      {locked ? (
        <div className="px-2 pb-1.5 text-muted-foreground/80 text-xs">
          {ULTRATHINK_IN_BODY_NOTE}
        </div>
      ) : null}
      {choices.map((option, index) => (
        <LevelRow
          key={option.id}
          label={option.label}
          bars={bars.get(option.id)}
          selected={option.id === value}
          tabStop={shown ? option.id === value : index === 0}
          description={option.description}
          note={levelNote(option.id)}
          // One that is called so needs no second word for it.
          isDefault={option.isDefault && !option.label.startsWith('Default')}
          disabled={locked}
          onPick={() => traits.changeSelect(descriptor, option.id)}
        />
      ))}
    </>
  )
}

function NoEffortRow() {
  const { classes } = LOOKS[usePickerLook()]
  return (
    <div
      className={cn(
        'flex h-8 items-center px-2 text-ink-faint text-sm',
        classes.noLevels,
      )}
    >
      No effort levels
    </div>
  )
}

/** The model picker's effort column: the selected model's levels and its other options. */
export function ComposerEffortColumn(props: {
  traits: TraitsSelectionInput | null
}) {
  const { classes, controlsOf, EffortHeading } = LOOKS[usePickerLook()]
  const picker = use(DockedPickerContext)
  const visibility = props.traits
    ? getTraitsSectionVisibility(props.traits)
    : null
  const controls = visibility
    ? controlsOf(visibility.selectDescriptors, visibility.booleanDescriptors)
    : null
  return (
    <>
      <EffortHeading
        label={
          controls?.effort?.descriptor.label ??
          (controls?.others.length ? 'Options' : 'Effort')
        }
        modelLabel={visibility?.modelIsUnavailable ? null : picker.modelLabel}
      />
      <div
        data-effort-list
        className={cn(
          'flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain max-sm:overscroll-auto',
          classes.effortList,
        )}
        // Capture, so Up and Down on an option row move rows instead of opening its menu.
        onKeyDownCapture={moveBetweenRows}
      >
        {props.traits ? (
          <EffortLevels traits={props.traits} />
        ) : (
          <NoEffortRow />
        )}
      </div>
    </>
  )
}
