import { expect, it } from 'vitest'
import { moveStar, type PinnedModel } from '@/lib/pinned-models'
import { placeOfStar } from './star-place'

const stars = (...ids: string[]): PinnedModel[] =>
  ids.map((id) => ({ id, effort: 'default', harness: 'iii' }))
const offered = new Set(['a', 'b', 'c'])

/** The order after `id` was put at `to` among the stars one sees. */
function placed(list: PinnedModel[], id: string, to: number) {
  const favorites = list.map((one) => ({ instanceId: 'iii', model: one.id }))
  const at = placeOfStar(favorites, 'iii', offered, to)
  return moveStar(list, id, 'iii', at).map((one) => one.id)
}

it('counts only the models that are offered now', () => {
  const list = stars('gone', 'a', 'b', 'c')
  expect(placed(list, 'a', 1)).toEqual(['gone', 'b', 'a', 'c'])
  expect(placed(list, 'c', 0)).toEqual(['gone', 'c', 'a', 'b'])
  expect(placed(list, 'a', 2)).toEqual(['gone', 'b', 'c', 'a'])
})

it('steps over one that is away in between', () => {
  const list = stars('a', 'gone', 'b')
  expect(placed(list, 'a', 1)).toEqual(['gone', 'b', 'a'])
  expect(placed(list, 'b', 0)).toEqual(['b', 'a', 'gone'])
})

it('puts one behind the last when nobody stands there', () => {
  expect(placed(stars('a', 'b'), 'a', 5)).toEqual(['b', 'a'])
})
