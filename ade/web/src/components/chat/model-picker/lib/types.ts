/**
 * What the picker is drawn from. A harness is a provider instance here, and
 * what can be chosen for a model is a list of choices and switches, so the
 * picker knows none of them by name. `option_descriptors` of
 * `router::models::list` has this shape.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

/** A harness's id. */
export type ProviderInstanceId = string
/** What kind of harness it is: the same id here, iii has one of each. */
export type ProviderDriverKind = string

export interface ProviderOptionChoice {
  id: string
  label: string
  description?: string
  isDefault?: boolean
}

interface ProviderOptionDescriptorBase {
  id: string
  label: string
  description?: string
}

export interface SelectProviderOptionDescriptor
  extends ProviderOptionDescriptorBase {
  type: 'select'
  options: ReadonlyArray<ProviderOptionChoice>
  currentValue?: string
  /** Choices a word in the prompt sets: shown when it does, never offered. */
  promptInjectedValues?: ReadonlyArray<string>
  /**
   * `reasoning` marks the reasoning control when its id is an agent's own, such
   * as an ACP `thought_level`. `mode` marks the agent's own session mode, which
   * can skip approvals.
   */
  role?: 'reasoning' | 'mode'
}

export interface BooleanProviderOptionDescriptor
  extends ProviderOptionDescriptorBase {
  type: 'boolean'
  currentValue?: boolean
  role?: 'mode'
}

export type ProviderOptionDescriptor =
  | SelectProviderOptionDescriptor
  | BooleanProviderOptionDescriptor

export interface ProviderOptionSelection {
  id: string
  value: string | boolean
}

export interface ModelCapabilities {
  optionDescriptors?: ReadonlyArray<ProviderOptionDescriptor>
}

/** A model on a harness with what was chosen for it. */
export interface ModelSelection {
  instanceId: ProviderInstanceId
  model: string
  options?: ReadonlyArray<ProviderOptionSelection>
}
