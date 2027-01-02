import { useEffect, useSyncExternalStore } from 'react'
import { withoutUnavailableProviders } from '@/hooks/use-model-picker-source'
import {
  catalogRowsToModelOptions,
  fetchHarnessModels,
  type ProviderListEntry,
  preferredStartingModel,
  subscribeHarnessModelChanges,
} from '@/lib/models-catalog'
import type { ModelOption } from '@/types/chat'

/** One harness's models, as the picker lists them. */
export interface HarnessModels {
  options: ModelOption[]
  providers: ProviderListEntry[]
  /** `failed` keeps the last list that was read, if there was one. */
  state: 'loading' | 'ready' | 'failed'
}

const LOADING: HarnessModels = { options: [], providers: [], state: 'loading' }

/**
 * The last list each harness gave, for the whole tab: the picker opens on
 * what it showed before and re-reads behind it, so nothing blinks.
 */
let lists: ReadonlyMap<string, HarnessModels> = new Map()
const listeners = new Set<() => void>()

function subscribe(onChange: () => void): () => void {
  listeners.add(onChange)
  return () => {
    listeners.delete(onChange)
  }
}
const readLists = () => lists

/** A new map each time: what was drawn from the old one is drawn again. */
function keep(harness: string, next: HarnessModels): void {
  lists = new Map(lists).set(harness, next)
  for (const listener of [...listeners]) listener()
}

export function resetHarnessModelsForTests(): void {
  lists = new Map()
}

/** A person waits for it with their message sent. */
const SEND_READ_MS = 10_000

/**
 * One model of a harness, for a send that can't wait for the page to have read
 * the list. Undefined when the harness doesn't list it; rejects when it doesn't
 * answer.
 */
export async function readHarnessModel(
  harness: string,
  id: ModelOption['id'],
): Promise<ModelOption | undefined> {
  const known = lists.get(harness)?.options.find((option) => option.id === id)
  if (known) return known
  const { rows } = await fetchHarnessModels(harness, SEND_READ_MS)
  return catalogRowsToModelOptions(rows).find((option) => option.id === id)
}

/**
 * The model lists of `harnesses` while the picker is open, each
 * read on its own: a slow or broken agent holds back only its own tab. They
 * follow `harness::harnesses::on-models-changed` until the picker closes.
 */
export function useHarnessModels(
  harnesses: readonly string[],
): (harness: string) => HarnessModels {
  const known = useSyncExternalStore(subscribe, readLists, readLists)
  const key = JSON.stringify(harnesses)

  useEffect(() => {
    let closed = false
    const disposers: Array<() => void> = []
    const latest = new Map<string, number>()

    const read = async (harness: string) => {
      const turn = (latest.get(harness) ?? 0) + 1
      latest.set(harness, turn)
      let next: HarnessModels
      try {
        const { rows, providers } = await fetchHarnessModels(harness)
        next = {
          options: catalogRowsToModelOptions(
            withoutUnavailableProviders(rows, providers),
          ),
          providers,
          state: 'ready',
        }
      } catch {
        next = { ...(lists.get(harness) ?? LOADING), state: 'failed' }
      }
      // A later read of the same harness has the newer answer.
      if (latest.get(harness) !== turn) return
      keep(harness, next)
    }

    for (const harness of JSON.parse(key) as string[]) {
      void read(harness)
      void subscribeHarnessModelChanges(harness, () => {
        if (!closed) void read(harness)
      }).then((dispose) => {
        if (closed) dispose()
        else disposers.push(dispose)
      })
    }
    return () => {
      closed = true
      for (const dispose of disposers) dispose()
    }
  }, [key])

  return (harness) => known.get(harness) ?? LOADING
}

/** The model an agent starts on when none is named: the one its service
 *  suggests, else the first of its list. */
export function startingModelOf({
  options,
  providers,
}: HarnessModels): ModelOption['id'] | null {
  const suggested = preferredStartingModel(
    providers,
    new Set(options.map(({ id }) => id)),
  )
  return suggested ?? options[0]?.id ?? null
}
