/**
 * Where each of a model's options sits: the column, or the footer.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { isReasoningControl } from './lib/model-traits'
import type { ProviderOptionDescriptor } from './lib/types'

export type SelectDescriptor = Extract<
  ProviderOptionDescriptor,
  { type: 'select' }
>
export type BooleanDescriptor = Extract<
  ProviderOptionDescriptor,
  { type: 'boolean' }
>

/** Service tiers, Claude's Fast mode, and Ultracode sit in the footer, not the column. */
export function splitSpeed(
  selects: ReadonlyArray<SelectDescriptor>,
  toggles: ReadonlyArray<BooleanDescriptor>,
) {
  const speedSelect =
    selects.find((descriptor) => descriptor.id === 'serviceTier') ?? null
  // Beside a list of speeds it is an option like any other, in the column.
  const fastToggle = speedSelect
    ? null
    : (toggles.find((descriptor) => descriptor.id === 'fastMode') ?? null)
  const ultracodeToggle =
    toggles.find((descriptor) => descriptor.id === 'ultracode') ?? null
  return {
    speedSelect,
    fastToggle,
    ultracodeToggle,
    columnSelects: selects.filter((descriptor) => descriptor !== speedSelect),
    columnToggles: toggles.filter(
      (descriptor) =>
        descriptor !== fastToggle && descriptor !== ultracodeToggle,
    ),
  }
}

export type ColumnControl =
  | { kind: 'select'; descriptor: SelectDescriptor }
  | { kind: 'boolean'; descriptor: BooleanDescriptor }

/**
 * The column lists the model's reasoning levels under the header that names it. Other options,
 * such as an agent's session mode, sit below as one row each.
 */
export function columnControls(
  selects: ReadonlyArray<SelectDescriptor>,
  toggles: ReadonlyArray<BooleanDescriptor>,
) {
  const { columnSelects, columnToggles } = splitSpeed(selects, toggles)
  const controls: ReadonlyArray<ColumnControl> = [
    ...columnSelects.map((descriptor) => ({
      kind: 'select' as const,
      descriptor,
    })),
    ...columnToggles.map((descriptor) => ({
      kind: 'boolean' as const,
      descriptor,
    })),
  ]
  const effort =
    controls.find((control) => isReasoningControl(control.descriptor)) ?? null
  return { effort, others: controls.filter((control) => control !== effort) }
}

/** After the options a model has of its own: how fast it runs, and Ultracode. */
const LAST = ['serviceTier', 'fastMode', 'ultracode']

/** The same column with speed and Ultracode in it, last: for a look without a footer. */
export function allControls(
  selects: ReadonlyArray<SelectDescriptor>,
  toggles: ReadonlyArray<BooleanDescriptor>,
) {
  const controls: ReadonlyArray<ColumnControl> = [
    ...selects.map((descriptor) => ({ kind: 'select' as const, descriptor })),
    ...toggles.map((descriptor) => ({ kind: 'boolean' as const, descriptor })),
  ]
  const place = ({ descriptor }: ColumnControl) => LAST.indexOf(descriptor.id)
  const effort =
    controls.find(
      (control) => place(control) < 0 && isReasoningControl(control.descriptor),
    ) ?? null
  const others = controls.filter((control) => control !== effort)
  return { effort, others: [...others].sort((a, b) => place(a) - place(b)) }
}
