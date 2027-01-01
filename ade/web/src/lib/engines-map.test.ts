import { expect, it } from 'vitest'
import {
  fitMap,
  layoutMap,
  MAP_BROWSER_ID,
  MAP_FOLD_SHOWN_MAX,
  type MapEngine,
  type MapRect,
  type MapState,
  mapCanvasHeight,
  mapFocusRects,
  mapFolds,
  mapLayoutWidth,
  mapShapeKey,
  nextOnMap,
  searchMap,
  zoomMap,
} from './engines-map'

const engine = (
  id: string,
  state: MapState = 'reachable',
  more: Partial<MapEngine> = {},
): MapEngine => ({
  id,
  label: id,
  icon: 'server',
  way: 'network',
  state,
  current: state === 'in-use',
  off: false,
  failed: state === 'failed',
  ...more,
})
const many = (count: number, state?: MapState, more?: Partial<MapEngine>) =>
  Array.from({ length: count }, (_, n) =>
    engine(`${state ?? 'ok'}${more?.off ? '-off' : ''} ${n}`, state, more),
  )
const NONE: ReadonlySet<string> = new Set()
const overlap = (a: MapRect, b: MapRect) =>
  a.x < b.x + b.width &&
  b.x < a.x + a.width &&
  a.y < b.y + b.height &&
  b.y < a.y + a.height

it.each([
  ['one', 1, undefined],
  ['a few on a narrow page', 4, 420],
  ['a few on a wide page', 4, 1100],
  ['forty', 40, 700],
])('places %s with nothing overlapping or out of bounds', (_, count, width) => {
  const engines = [
    engine('home', 'in-use'),
    ...many(count),
    engine('a name that needs two lines'),
    ...many(count, 'failed'),
    ...many(count, 'idle', { off: true }),
  ]
  for (const open of [NONE, new Set(['fold:failed', 'fold:off'])]) {
    const folds = mapFolds(engines, open)
    const layout = layoutMap(engines, folds, width)
    const rects = [...mapFocusRects(layout).values()]
    rects.push(...[...layout.wires.values()].map((wire) => wire.pill))
    rects.forEach((rect, index) => {
      expect(rect.x).toBeGreaterThanOrEqual(0)
      expect(rect.y).toBeGreaterThanOrEqual(0)
      expect(rect.x + rect.width).toBeLessThanOrEqual(layout.width)
      expect(rect.y + rect.height).toBeLessThanOrEqual(layout.height)
      for (const other of rects.slice(index + 1)) {
        expect(overlap(rect, other)).toBe(false)
      }
    })
  }
})

it('moves nothing when only a state changes', () => {
  const before = [engine('a', 'checking'), engine('b')]
  const after = [engine('a', 'failed'), engine('b', 'in-use')]
  expect(mapShapeKey(after, mapFolds(after, NONE))).toBe(
    mapShapeKey(before, mapFolds(before, NONE)),
  )
  expect(layoutMap(after)).toEqual(layoutMap(before))
})

it('folds what can’t be used once there are many, each reason apart', () => {
  const few = [...many(6, 'failed'), ...many(6)]
  expect(mapFolds(few, NONE)).toEqual([])
  const engines = [
    ...many(10),
    ...many(30, 'failed'),
    ...many(2, 'idle', { off: true }),
  ]
  const [failed, ...others] = mapFolds(engines, NONE)
  // Two that are off are too few for a card of their own.
  expect(others).toEqual([])
  expect(failed.memberIds).toHaveLength(30)
  // By number, not by letter.
  expect(failed.memberIds.slice(0, 3)).toEqual([
    'failed 0',
    'failed 1',
    'failed 2',
  ])
  expect(failed.shownIds).toHaveLength(MAP_FOLD_SHOWN_MAX)
  expect(layoutMap(engines, [failed]).nodes.has('failed 0')).toBe(false)
  const open = layoutMap(engines, mapFolds(engines, new Set([failed.id])))
  expect(open.nodes.has('failed 0')).toBe(true)
  expect(open.nodes.has('failed 29')).toBe(false)
  expect(open.folds.get(failed.id)?.more).not.toBeNull()
})

it('opens a fold without moving a card above it, or this browser', () => {
  const engines = [
    ...many(10),
    ...many(5, 'failed'),
    ...many(5, 'idle', { off: true }),
  ]
  const closed = layoutMap(engines, mapFolds(engines, NONE))
  const open = layoutMap(engines, mapFolds(engines, new Set(['fold:failed'])))
  for (const id of ['ok 0', 'ok 9', MAP_BROWSER_ID]) {
    expect(open.nodes.get(id)).toEqual(closed.nodes.get(id))
  }
  expect(open.folds.get('fold:failed')?.face).toEqual(
    closed.folds.get('fold:failed')?.face,
  )
  expect(open.width).toBe(closed.width)
})

it('finds engines by name, without accents, in name order', () => {
  const engines = [
    engine('2', 'reachable', { label: 'Büro 10' }),
    engine('1', 'reachable', { label: 'Büro 2' }),
    engine('3', 'reachable', { label: 'Attic' }),
  ]
  expect(searchMap(engines, ' buro ')).toEqual(['1', '2'])
  expect(searchMap(engines, '')).toEqual([])
})

it('moves by arrow to the nearest card', () => {
  const rects = mapFocusRects(
    layoutMap([engine('a'), engine('b'), engine('c')]),
  )
  expect(nextOnMap(rects, 'a', 'down')).toBe('b')
  expect(nextOnMap(rects, 'a', 'up')).toBeNull()
  expect(nextOnMap(rects, 'c', 'left')).toBe(MAP_BROWSER_ID)
  expect(nextOnMap(rects, MAP_BROWSER_ID, 'right')).toBe('b')
  expect(nextOnMap(rects, 'gone', 'up')).toBeNull()
})

it('fits the map, and zooms around a point', () => {
  const width = mapLayoutWidth(815)
  expect(width).toBe(800)
  const layout = layoutMap(many(5), [], width)
  const height = mapCanvasHeight(layout, width, { min: 180, max: 840 })
  const view = fitMap(layout, { width, height })
  expect(view.x).toBeGreaterThanOrEqual(0)
  expect(view.x + layout.width * view.scale).toBeLessThanOrEqual(width)
  expect(view.y + layout.height * view.scale).toBeLessThanOrEqual(height)
  const at = { x: 100, y: 50 }
  const under = (v: typeof view) => [
    (at.x - v.x) / v.scale,
    (at.y - v.y) / v.scale,
  ]
  const near = zoomMap(view, 1.25, at, view.scale)
  expect(near.scale).toBeCloseTo(view.scale * 1.25)
  for (const [index, value] of under(near).entries()) {
    expect(value).toBeCloseTo(under(view)[index])
  }
  expect(zoomMap(view, 100, at, view.scale).scale).toBe(2)
  expect(zoomMap(view, 0.001, at, view.scale).scale).toBe(0.3)
})

it('keeps a fold together while its engines are asked again', () => {
  const before = [...many(10), ...many(5, 'failed')]
  const during = before.map((e) =>
    e.failed ? { ...e, state: 'checking' as const } : e,
  )
  expect(mapShapeKey(during, mapFolds(during, NONE))).toBe(
    mapShapeKey(before, mapFolds(before, NONE)),
  )
})

it('never folds the engine this tab is on', () => {
  const mine = engine('mine', 'failed', { current: true, off: true })
  const folds = mapFolds(
    [
      mine,
      ...many(10),
      ...many(3, 'failed'),
      ...many(3, 'idle', { off: true }),
    ],
    NONE,
  )
  expect(folds.map((fold) => fold.memberIds.length)).toEqual([3, 3])
  expect(folds.flatMap((fold) => fold.memberIds)).not.toContain('mine')
})

it('keeps the text of a tall map readable, and starts at its top', () => {
  const layout = layoutMap(many(12), [], 800)
  const canvas = { width: 800, height: 720 }
  const view = fitMap(layout, canvas)
  expect(view.scale).toBe(0.85)
  expect(layout.height * view.scale).toBeGreaterThan(canvas.height)
  expect(view.y).toBeGreaterThan(0)
  expect(view.y).toBeLessThan(40)
})

it('goes left from a card to this browser, not to the fold below', () => {
  const engines = [...many(10), ...many(3, 'failed')]
  const rects = mapFocusRects(layoutMap(engines, mapFolds(engines, NONE)))
  expect(nextOnMap(rects, 'ok 9', 'left')).toBe(MAP_BROWSER_ID)
})
