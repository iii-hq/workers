/**
 * The order of the picker's rows.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type { ProviderInstanceId } from './types'

export interface ProviderModelItem {
  readonly slug: string
  readonly instanceId: ProviderInstanceId
}

export function providerModelKey(
  instanceId: ProviderInstanceId,
  slug: string,
): string {
  return `${instanceId}:${slug}`
}

/** Favorites first when grouped, then the harnesses' order, then as listed. */
export function sortProviderModelItems<T extends ProviderModelItem>(
  items: ReadonlyArray<T>,
  options: {
    readonly favoriteModelKeys: ReadonlySet<string>
    readonly groupFavorites: boolean
    readonly instanceOrder: ReadonlyArray<ProviderInstanceId>
  },
): T[] {
  const order = new Map(options.instanceOrder.map((id, index) => [id, index]))
  // In the order the person gave them.
  const stars = new Map(
    [...options.favoriteModelKeys].map((key, index) => [key, index]),
  )
  const star = (item: T) =>
    stars.get(providerModelKey(item.instanceId, item.slug)) ?? stars.size
  const grouped = (item: T) => (options.groupFavorites ? star(item) : 0)
  const instance = (item: T) => order.get(item.instanceId) ?? order.size
  // The sort is stable, so what ties stays as listed.
  return [...items].sort(
    (a, b) =>
      grouped(a) - grouped(b) || instance(a) - instance(b) || star(a) - star(b),
  )
}
