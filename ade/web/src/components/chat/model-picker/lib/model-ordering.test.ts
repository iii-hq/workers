import { expect, it } from 'vitest'
import { sortProviderModelItems } from './model-ordering'

const items = ['b/2', 'a/2', 'a/1', 'c/1'].map((key) => {
  const [instanceId, slug] = key.split('/')
  return { instanceId, slug }
})
const sorted = (groupFavorites: boolean, instanceOrder: string[]) =>
  sortProviderModelItems(items, {
    favoriteModelKeys: new Set(['a:1', 'c:1']),
    groupFavorites,
    instanceOrder,
  }).map(({ instanceId, slug }) => `${instanceId}/${slug}`)

it('puts favorites first within a harness and keeps the rest as listed', () => {
  expect(sorted(true, [])).toEqual(['a/1', 'c/1', 'b/2', 'a/2'])
})

it('lists the favorites by harness, one that is not known last', () => {
  expect(sorted(false, ['a', 'b'])).toEqual(['a/2', 'a/1', 'b/2', 'c/1'])
})
