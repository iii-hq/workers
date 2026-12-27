/**
 * The model a chat keeps showing while its harness is away.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type { ModelEsque } from './providerIconUtils'

/** Keeps a hidden model visible while its provider is locked or turned off. */
export function retainedModelWhileProviderLocked(
  entry: {
    readonly enabled: boolean
    readonly isAvailable: boolean
    readonly models: ReadonlyArray<
      Pick<ModelEsque, 'slug' | 'name' | 'shortName' | 'subProvider'>
    >
  } | null,
  model: string,
): ModelEsque | undefined {
  if (!entry || (entry.enabled && entry.isAvailable) || !model) return undefined
  return (
    entry.models.find((candidate) => candidate.slug === model) ?? {
      slug: model,
      name: model,
    }
  )
}
