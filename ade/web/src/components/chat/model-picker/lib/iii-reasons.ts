import type { HarnessEntry } from '@/lib/harnesses'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import type { ModelId } from '@/types/chat'
import { providerForModel, providerName } from '../../model-picker-presentation'

/** The rows that name no model of a list; model ids are `provider::id`. */
export const AUTOMATIC_MODEL = ':automatic'
/** A harness that takes no model from outside: it is picked as it is. */
export const OWN_MODEL = ':own'

export const providerLabel = (
  providers: ReadonlyArray<ProviderListEntry>,
  id: string,
) =>
  providerName(id, providers.find((one) => one.id === id)?.display_name) ?? id

/** Why a model's provider can't serve it now; null when it can. */
export function providerReason(
  providers: ReadonlyArray<ProviderListEntry>,
  model: ModelId,
): string | null {
  const provider = providers.find((one) => one.id === providerForModel(model))
  if (!provider) return null
  const name = providerLabel(providers, provider.id)
  if (discoveryBlocksModels(provider)) return `${name} refuses this key.`
  if (provider.available === false) return `${name} is not running.`
  // One that signs in by itself has no key to name.
  if (provider.configured === false && provider.credential_env_var)
    return `${name} has to be set up first.`
  return null
}

/** A harness that names no models is one row: itself. */
export const ownModelRow = (harness: HarnessEntry) => ({
  slug: OWN_MODEL,
  name: `${harness.name}'s own model`,
  shortName: harness.name,
  isFixed: true,
})
