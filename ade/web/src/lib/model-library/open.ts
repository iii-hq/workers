/**
 * Anyone may ask for the Providers dialog: ⌘K's provider rows open it on a
 * provider's settings, or with its search filled in so a provider not yet
 * installed shows with its Add provider action. `add-provider` is the dialog
 * for everything one can add, agents too.
 * `ModelLibraryHost` answers.
 */

import type { RegistryWorker } from '@/lib/workers-registry'

export type ModelLibraryRequest =
  | { view: 'library'; query?: string; registryWorkers?: RegistryWorker[] }
  | { view: 'provider'; providerId: string }
  | { view: 'add-provider' }

type Listener = (request: ModelLibraryRequest) => void

const listeners = new Set<Listener>()

export function requestModelLibrary(
  request: ModelLibraryRequest = { view: 'library' },
): void {
  for (const listener of [...listeners]) listener(request)
}

export function onModelLibraryRequest(listener: Listener): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
