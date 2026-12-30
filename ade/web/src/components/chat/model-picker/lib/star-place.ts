import type { ModelPick } from './picker-props'

/** The starred models of a harness that it offers now, in the person's order. */
export function starsOffered<T extends ModelPick>(
  favorites: ReadonlyArray<T>,
  instanceId: string,
  offered: ReadonlySet<string>,
): T[] {
  return favorites.filter(
    (star) => star.instanceId === instanceId && offered.has(star.model),
  )
}

/**
 * Where a star goes in the whole list to stand at `to` among those one sees:
 * a model that is away keeps its star and its place, and takes up no step.
 */
export function placeOfStar(
  favorites: ReadonlyArray<ModelPick>,
  instanceId: string,
  offered: ReadonlySet<string>,
  to: number,
): number {
  const all = favorites.filter((star) => star.instanceId === instanceId)
  const there = starsOffered(all, instanceId, offered)[to]
  return there ? all.indexOf(there) : all.length
}
