/**
 * A harness of the catalogue as the picker sees it: an instance with a state
 * and models. The picker's side of this shape (`status`, `isAvailable`, what
 * counts as ready) is T3 Code's.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type HarnessEntry, harnessStateLabel } from '@/lib/harnesses'
import type { ModelEsque } from '../providerIconUtils'
import type { ServerProviderSubProvider } from './sub-providers'
import type { ProviderDriverKind, ProviderInstanceId } from './types'

export interface ProviderInstanceEntry {
  readonly instanceId: ProviderInstanceId
  readonly driverKind: ProviderDriverKind
  readonly displayName: string
  /** The catalogue's row, for the logo. */
  readonly harness: HarnessEntry
  readonly enabled: boolean
  readonly installed: boolean
  readonly status: 'ready' | 'warning' | 'error' | 'disabled'
  readonly isAvailable: boolean
  readonly models: ReadonlyArray<ModelEsque>
  readonly snapshot: {
    /** Why it is not ready, or what is wrong with its list. */
    readonly message?: string
    readonly subProviders?: ReadonlyArray<ServerProviderSubProvider>
    /** What the button beside the message does, when not "open its settings". */
    readonly setupLabel?: string
    readonly signedOut: boolean
  }
}

export interface HarnessModelsState {
  readonly models: ReadonlyArray<ModelEsque>
  /** `failed` keeps the list read before, if there was one. */
  readonly state: 'loading' | 'ready' | 'failed'
  readonly subProviders?: ReadonlyArray<ServerProviderSubProvider>
  /** What a ready harness still needs before it has a model to offer. */
  readonly notice?: string
  readonly setupLabel?: string
}

export function providerInstanceEntry(
  harness: HarnessEntry,
  { models, state, subProviders, notice, setupLabel }: HarnessModelsState,
  defaultHarness: string,
): ProviderInstanceEntry {
  const ready = harness.state === 'ready'
  const message = ready
    ? state === 'failed'
      ? `${harness.name} did not answer. Its models show once it does.`
      : notice
    : harness.detail || harnessStateLabel(harness, defaultHarness)
  return {
    instanceId: harness.id,
    driverKind: harness.id,
    displayName: harness.name,
    harness,
    enabled: true,
    installed: harness.state !== 'install',
    status: !ready ? 'error' : state === 'failed' ? 'warning' : 'ready',
    isAvailable: true,
    models,
    snapshot: {
      ...(message ? { message } : {}),
      ...(subProviders ? { subProviders } : {}),
      ...(ready && notice && setupLabel ? { setupLabel } : {}),
      signedOut: harness.state === 'sign_in',
    },
  }
}

/** Its models can be picked: also with a warning, or with the list read before. */
export function isProviderInstancePickerReady(
  entry: ProviderInstanceEntry,
): boolean {
  return (
    entry.enabled &&
    entry.isAvailable &&
    (entry.status === 'ready' || entry.status === 'warning')
  )
}

export function isProviderInstancePickerVisible(
  entry: ProviderInstanceEntry,
): boolean {
  return entry.enabled
}
