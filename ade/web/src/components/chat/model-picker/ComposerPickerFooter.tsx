/**
 * The picker's footer: speed and Ultracode stay one click away.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

import { Workflow as WorkflowIcon } from '@iii-workers/icons'
import type { KeyboardEvent } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { FastBolt } from './EffortGlyph'
import { splitSpeed } from './effort-controls'
import { selectableProviderOptionChoices } from './lib/model-options'
import { serviceTierSpeed } from './lib/model-traits'
import { RowTooltip } from './RowTooltip'
import {
  getTraitsSectionVisibility,
  type TraitsSelectionInput,
  traitsSelection,
} from './traits'

const FOOTER_SEGMENT =
  'flex h-6 cursor-pointer items-center justify-center gap-1 px-2 text-muted-foreground text-xs outline-none first:rounded-l-md last:rounded-r-md hover:text-foreground data-checked:bg-input/72 data-checked:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset forced-colors:data-checked:outline-2 forced-colors:data-checked:outline-solid forced-colors:data-checked:-outline-offset-2 forced-colors:focus-visible:outline-2 forced-colors:focus-visible:outline-dashed forced-colors:focus-visible:-outline-offset-2 forced-colors:data-checked:focus-visible:outline-4 forced-colors:data-checked:focus-visible:outline-double forced-colors:data-checked:focus-visible:-outline-offset-4'

function SpeedSegment(props: {
  checked: boolean
  label: string
  speed: 'fast' | 'ultrafast' | null
  description?: string | undefined
  /** The group's one tab stop; the arrows go on from it. */
  tabStop: boolean
  onPick: () => void
}) {
  const { speed } = props
  const buttonProps = {
    type: 'button',
    role: 'radio',
    'aria-checked': props.checked,
    'data-checked': props.checked || undefined,
    tabIndex: props.tabStop ? 0 : -1,
    className: FOOTER_SEGMENT,
    onClick: props.onPick,
  } as const
  const content = (
    <>
      {speed ? <FastBolt ultra={speed === 'ultrafast'} /> : null}
      {props.label}
    </>
  )
  if (!props.description)
    return <Pressable {...buttonProps}>{content}</Pressable>
  return (
    <RowTooltip
      render={<Pressable {...buttonProps} />}
      label={props.description}
    >
      {content}
    </RowTooltip>
  )
}

/** The arrows move between the speeds, as between the levels above. */
function moveBetweenSpeeds(event: KeyboardEvent<HTMLElement>) {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[
    event.key
  ]
  if (!step || event.altKey || event.ctrlKey || event.metaKey) return
  const speeds = [
    ...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]'),
  ]
  const at = speeds.findIndex((one) => one === event.target)
  if (at < 0) return
  event.preventDefault()
  event.stopPropagation()
  speeds[(at + step + speeds.length) % speeds.length]?.focus()
}

function SpeedControl(props: { traits: TraitsSelectionInput }) {
  const traits = traitsSelection(props.traits)
  const { speedSelect, fastToggle } = splitSpeed(
    traits.selectDescriptors,
    traits.booleanDescriptors,
  )
  if (traits.modelIsUnavailable || (!speedSelect && !fastToggle)) return null
  const choices = speedSelect
    ? selectableProviderOptionChoices(speedSelect)
    : []
  const chosen = speedSelect && traits.selectValue(speedSelect)
  const shown = choices.some(({ id }) => id === chosen)
  return (
    <div
      role="radiogroup"
      aria-label={speedSelect?.label ?? fastToggle?.label}
      className="flex rounded-lg bg-input/40 p-0.5"
      onKeyDown={moveBetweenSpeeds}
    >
      {speedSelect
        ? choices.map((option, index) => (
            <SpeedSegment
              key={option.id}
              checked={option.id === chosen}
              tabStop={shown ? option.id === chosen : index === 0}
              speed={serviceTierSpeed(option)}
              label={option.label}
              description={option.description}
              onPick={() => traits.changeSelect(speedSelect, option.id)}
            />
          ))
        : fastToggle
          ? ([false, true] as const).map((value) => (
              <SpeedSegment
                key={String(value)}
                checked={(fastToggle.currentValue === true) === value}
                tabStop={(fastToggle.currentValue === true) === value}
                speed={value ? 'fast' : null}
                label={value ? 'Fast' : 'Standard'}
                onPick={() => traits.changeBoolean(fastToggle.id, value)}
              />
            ))
          : null}
    </div>
  )
}

function UltracodeControl(props: { traits: TraitsSelectionInput }) {
  const traits = traitsSelection(props.traits)
  const { ultracodeToggle } = splitSpeed(
    traits.selectDescriptors,
    traits.booleanDescriptors,
  )
  if (traits.modelIsUnavailable || !ultracodeToggle) return null
  const on = ultracodeToggle.currentValue === true
  return (
    <div className="flex rounded-lg bg-input/40 p-0.5">
      <Pressable
        type="button"
        aria-pressed={on}
        data-checked={on || undefined}
        className={FOOTER_SEGMENT}
        onClick={() => traits.changeBoolean(ultracodeToggle.id, !on)}
      >
        <WorkflowIcon aria-hidden="true" className="size-3" />
        {ultracodeToggle.label}
      </Pressable>
    </div>
  )
}

/** Nothing for a model without either, so the popup has no empty strip. */
export function ComposerPickerFooter(props: {
  traits: TraitsSelectionInput | null
}) {
  if (!props.traits) return null
  const { modelIsUnavailable, selectDescriptors, booleanDescriptors } =
    getTraitsSectionVisibility(props.traits)
  const speed = splitSpeed(selectDescriptors, booleanDescriptors)
  if (
    modelIsUnavailable ||
    !(speed.speedSelect || speed.fastToggle || speed.ultracodeToggle)
  )
    return null
  return (
    <div className="flex flex-wrap items-center gap-2 border-t border-border/70 bg-muted/40 px-3 py-2">
      <SpeedControl traits={props.traits} />
      <UltracodeControl traits={props.traits} />
    </div>
  )
}
