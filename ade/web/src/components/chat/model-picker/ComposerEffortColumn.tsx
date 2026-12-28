/**
 * The picker's right column: the model's levels, then its other options.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

import { Check as CheckIcon } from '@iii-workers/icons'
import { type KeyboardEvent, use, useId } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { levelNote } from '@/lib/level-notes'
import { cn } from '@/lib/utils'
import {
  COLUMN_ROW,
  DockedPickerContext,
  OptionMenuRow,
  OptionSwitchRow,
} from './ComposerOptionRows'
import { type ColumnControl, columnControls } from './effort-controls'
import { selectableProviderOptionChoices } from './lib/model-options'
import { RowTooltip } from './RowTooltip'
import {
  getTraitsSectionVisibility,
  promptInBodyNote,
  type TraitsSelection,
  type TraitsSelectionInput,
  traitsSelection,
} from './traits'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** The Latin letter of a key on a layout without them (Russian, Greek, Hebrew). */
const latinKey = (event: globalThis.KeyboardEvent) =>
  /^[\p{L}\p{M}]+$/u.test(event.key) && !/\p{Script=Latin}/u.test(event.key)
    ? (event.code.match(/^Key([A-Z])$/)?.[1]?.toLowerCase() ?? event.key)
    : event.key

const COLUMN_LABEL =
  'px-2 pt-1.5 pb-1 font-medium text-muted-foreground text-xs'

function ColumnRow(props: {
  label: string
  /** Shown on hover; the column is too narrow to print it under the label. */
  description?: string | undefined
  /** What must be known before picking it: printed under the label, for touch too. */
  note?: string | undefined
  selected: boolean
  /** The column's one tab stop: the selected level, else the first when none shows as selected. */
  tabStop: boolean
  isDefault?: boolean | undefined
  disabled?: boolean
  onPick: () => void
}) {
  const noteId = useId()
  const rowProps = {
    type: 'button',
    role: 'radio',
    'aria-checked': props.selected,
    disabled: props.disabled,
    'data-effort-row': true,
    // Focus lands on a level after a model pick, and a typed letter finds one by its label.
    'data-effort-level': props.label,
    // Up and Down move between rows.
    tabIndex: props.tabStop ? 0 : -1,
    className: COLUMN_ROW,
    onClick: props.onPick,
  } as const
  const content = (
    <>
      <span className="min-w-0 flex-1 truncate">{props.label}</span>
      {props.selected ? (
        <>
          {props.isDefault ? (
            <span className="sr-only">{'Default'}</span>
          ) : null}
          <CheckIcon aria-hidden="true" className="size-3.5" />
        </>
      ) : props.isDefault ? (
        <span className="text-muted-foreground/70 text-xs">{'Default'}</span>
      ) : null}
    </>
  )
  const row = props.note
    ? {
        ...rowProps,
        className: cn(COLUMN_ROW, 'h-auto flex-wrap gap-y-0.5 py-1'),
        'aria-label': props.label,
        'aria-describedby': noteId,
      }
    : rowProps
  const inside = props.note ? (
    <>
      {content}
      <span id={noteId} className="w-full text-muted-foreground text-xs">
        {props.note}
      </span>
    </>
  ) : (
    content
  )
  if (!props.description) return <Pressable {...row}>{inside}</Pressable>
  return (
    <RowTooltip
      render={<Pressable {...row} />}
      label={props.description}
      side="right"
      wide
    >
      {inside}
    </RowTooltip>
  )
}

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
  const index = rows.findIndex((row) => row === focused)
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
  const traits = traitsSelection(props.traits)
  const { effort, others } = columnControls(
    traits.selectDescriptors,
    traits.booleanDescriptors,
  )
  if (traits.modelIsUnavailable) {
    return (
      <>
        {traits.descriptors.map((descriptor) => {
          const value = traits.currentLabel(descriptor)
          return value ? (
            <div key={descriptor.id}>
              <div className={COLUMN_LABEL}>{descriptor.label}</div>
              <div className="px-2 pb-1.5 text-muted-foreground/80 text-xs">
                {value}
              </div>
            </div>
          ) : null
        })}
      </>
    )
  }
  if (!effort && others.length === 0) return <NoEffortRow />
  // A word in the prompt's text locks the levels; the first option then holds the tab stop.
  const locked =
    effort?.descriptor.id === traits.primarySelectDescriptor?.id &&
    traits.promptInBodyText
  return (
    <>
      {effort ? (
        <EffortRows control={effort} traits={traits} locked={locked} />
      ) : null}
      {others.length > 0 ? (
        <div
          className={cn(
            'flex flex-col gap-0.5',
            effort && 'mt-1 border-t border-border/70 pt-1',
          )}
        >
          {others.map((control, index) =>
            control.kind === 'boolean' ? (
              <OptionSwitchRow
                key={control.descriptor.id}
                descriptor={control.descriptor}
                traits={traits}
                tabStop={(!effort || locked) && index === 0}
              />
            ) : (
              <OptionMenuRow
                key={control.descriptor.id}
                descriptor={control.descriptor}
                traits={traits}
                tabStop={(!effort || locked) && index === 0}
              />
            ),
          )}
        </div>
      ) : null}
    </>
  )
}

function EffortRows(props: {
  control: ColumnControl
  traits: TraitsSelection
  locked: boolean
}) {
  const { control, traits } = props
  const { descriptor } = control
  if (control.kind === 'boolean') {
    return (
      <div
        role="radiogroup"
        aria-label={descriptor.label}
        className="flex flex-col gap-0.5"
      >
        {([true, false] as const).map((value) => (
          <ColumnRow
            key={String(value)}
            label={value ? 'On' : 'Off'}
            selected={(control.descriptor.currentValue === true) === value}
            tabStop={(control.descriptor.currentValue === true) === value}
            onPick={() => traits.changeBoolean(descriptor.id, value)}
          />
        ))}
      </div>
    )
  }
  const { locked } = props
  const value = traits.selectValue(control.descriptor)
  const choices = [
    ...selectableProviderOptionChoices(control.descriptor),
    ...(descriptor.id === traits.primarySelectDescriptor?.id
      ? traits.promptLevels
      : []),
  ]
  const shown = choices.some((option) => option.id === value)
  return (
    <div
      role="radiogroup"
      aria-label={descriptor.label}
      className="flex flex-col gap-0.5"
    >
      {locked ? (
        <div className="px-2 pb-1.5 text-muted-foreground/80 text-xs">
          {promptInBodyNote(value)}
        </div>
      ) : null}
      {choices.map((option, index) => (
        <ColumnRow
          key={option.id}
          label={option.label}
          selected={option.id === value}
          tabStop={shown ? option.id === value : index === 0}
          description={option.description}
          note={levelNote(option.id)}
          // One that is called so needs no second word for it.
          isDefault={option.isDefault && !option.label.startsWith('Default')}
          disabled={locked}
          onPick={() => traits.changeSelect(control.descriptor, option.id)}
        />
      ))}
    </div>
  )
}

function NoEffortRow() {
  return (
    <div className="flex h-8 items-center px-2 text-muted-foreground text-sm">
      No effort levels
    </div>
  )
}

/** The model picker's effort column: the selected model's levels and its other options. */
export function ComposerEffortColumn(props: {
  traits: TraitsSelectionInput | null
}) {
  const picker = use(DockedPickerContext)
  const visibility = props.traits
    ? getTraitsSectionVisibility(props.traits)
    : null
  const controls =
    props.traits && visibility
      ? columnControls(
          visibility.selectDescriptors,
          visibility.booleanDescriptors,
        )
      : null
  return (
    <>
      {/* Matches the search row's box, so one rule runs across the top of the popup. */}
      <div className="shrink-0 px-3 pt-2.5">
        <div className="flex h-8.25 -translate-y-px items-center gap-2 border-b border-border/70 pb-1.5 text-sm">
          <span
            dir="auto"
            className="max-w-2/3 shrink-0 truncate text-muted-foreground"
          >
            {controls?.effort?.descriptor.label ??
              (controls?.others.length ? 'Options' : 'Effort')}
          </span>
          {visibility?.modelIsUnavailable ? null : (
            <span className="ms-auto min-w-0 truncate text-muted-foreground">
              {picker.modelLabel}
            </span>
          )}
        </div>
      </div>
      {/* pt-2.5 puts the first level on the same line as the first model. */}
      <div
        className="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain max-sm:overscroll-auto px-2 pt-2.5 pb-1.5"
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
