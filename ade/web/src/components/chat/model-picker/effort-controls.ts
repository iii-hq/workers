/**
 * Where each of a model's options sits in the column.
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

export type ColumnControl =
  | { kind: 'select'; descriptor: SelectDescriptor }
  | { kind: 'boolean'; descriptor: BooleanDescriptor }

/** After the options a model has of its own: how fast it runs, and Ultracode. */
const LAST = ['serviceTier', 'fastMode', 'ultracode']

/**
 * The column lists the model's reasoning levels under the header that names it. Other options,
 * such as an agent's session mode, sit below as one row each.
 */
export function columnControls(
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
