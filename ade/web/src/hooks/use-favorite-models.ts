import { useMemo, useState } from 'react'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  arrangeModels,
  isPinned,
  listedIn,
  mergePinnedModels,
  type PinnedModel,
  pinnedModelsFor,
  rememberEffort,
  savePinnedModels,
  toggleStar,
  usePinnedModels,
} from '@/lib/pinned-models'
import { saveLastModel, saveLastThinkingLevel } from '@/lib/storage'
import type { ModelId, ModelOption, ThinkingLevel } from '@/types/chat'

export interface FavoriteModels {
  /** This harness's favorites among `options`, in the person's order. */
  pinned: PinnedModel[]
  /** Those and the ones that lost their star here (`off`), offered or not. */
  listed: PinnedModel[]
  /**
   * Star a model, or take its star away. One that comes back is the favorite
   * it was: same place, same effort, still shared if it was.
   */
  toggle: (id: ModelId, effort: ThinkingLevel) => void
  /** Store a new order (or a model dropped at a place in it). */
  arrange: (next: PinnedModel[]) => void
  /** A favorite remembers the effort it is used at; other models do nothing. */
  rememberEffort: (id: ModelId, effort: ThinkingLevel) => void
}

/** One harness's favorites, for a picker that lists `options`. */
export function useFavoriteModels(
  harness: string,
  options: readonly ModelOption[],
): FavoriteModels {
  const stored = usePinnedModels()
  return useMemo(() => {
    const pinned = pinnedModelsFor(stored, harness, options)
    return {
      pinned,
      listed: listedIn(stored, harness),
      toggle: (id, effort) =>
        savePinnedModels(toggleStar(stored, id, harness, effort)),
      arrange: (next) => {
        const arranged = arrangeModels(stored, harness, next)
        savePinnedModels(arranged)
        // New chats follow the last chat's model; putting another model first
        // is the person choosing it, so the next chat starts there.
        const first = pinnedModelsFor(arranged, harness, options)[0]
        if (
          harness === DEFAULT_HARNESS_ID &&
          first &&
          first.id !== pinned[0]?.id
        ) {
          saveLastModel(first.id)
          saveLastThinkingLevel(first.effort)
        }
      },
      rememberEffort: (id, effort) => {
        if (isPinned(stored, id))
          savePinnedModels(rememberEffort(stored, id, harness, effort))
      },
    }
  }, [stored, harness, options])
}

export interface HeldFavorites {
  /** The rows to list: the favorites, with those that lost their star since. */
  shown: PinnedModel[]
  /**
   * Call before a star changes: the list keeps its rows until the picker
   * closes. One that came or went would put another model's star under the
   * pointer, and the next click would change that one.
   */
  hold: () => void
  /** The rows in a new order, those without a star included. */
  reorder: (next: PinnedModel[]) => void
}

/** The favorites as an open picker lists them. */
export function useHeldFavorites({
  pinned,
  listed,
  arrange,
  options,
}: Pick<FavoriteModels, 'pinned' | 'listed' | 'arrange'> & {
  options: readonly ModelOption[]
}): HeldFavorites {
  const [held, setHeld] = useState<PinnedModel[] | null>(null)
  // Only which rows there are is held. What they say is today's, and one
  // whose provider left meanwhile has no row to move.
  const shown = held
    ? held
        .filter(({ id }) => options.some((option) => option.id === id))
        .map(({ id, effort }) => entryOf(listed, id) ?? { id, effort, off: id })
    : pinned
  return {
    shown,
    hold: () => setHeld(held ?? pinned),
    reorder: (next) => {
      if (held) {
        const rows = held.filter(({ id }) => isPinned(shown, id))
        setHeld(mergePinnedModels(held, rows, next))
      }
      arrange(next)
    },
  }
}

const entryOf = (list: readonly PinnedModel[], id: ModelId) =>
  list.find((entry) => entry.id === id)
