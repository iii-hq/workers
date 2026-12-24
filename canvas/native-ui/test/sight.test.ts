/** The camera of the tests is a host's: each rule of `surface.view` and `surface.camera` it plays, by the reference. */
import { freeArea, goTo, resized } from '@iii-dev/native-ui/surface'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { SET, Sight, VIEW } from './sight'

const board = (id: string, x: number, size = 100) => ({ id, x, y: 0, w: size, h: size, title: id })

/** A host with nothing but a surface, which says what `props` have. */
async function surface(boards: ReturnType<typeof board>[], width = 400, height = 800) {
  const props: Record<string, unknown> = { testTag: 'surface', boards, labels: [], pins: [], inset: {}, selected: null }
  const node = { id: 1, type: 'Canvas', props, slots: {} as Record<string, unknown[]> }
  const messages: string[] = []
  const host = {
    messages,
    prop: (_: string, name: string) => props[name],
    tree: () => ({ type: 'Column', slots: { children: [node] } }),
    find: () => node,
    region: async () => {},
    settle: async () => {},
  }
  const sight = new Sight(host as unknown as TestHost, width, height)
  await sight.rest()
  const say = async (view: object) => {
    messages.push(JSON.stringify([[SET, 1, VIEW, view]]))
    await sight.rest()
  }
  const free = (w = width, h = height) => freeArea([w, h], props.inset as never)
  const world = () => ({ boards: props.boards, labels: [] }) as never
  return { sight, props, node, say, free, world }
}
const same = (a: object | null, b: object | null) => {
  const [one, two] = [a, b].map((camera) => Object.values(camera ?? {}).map((n) => Math.round(n * 1000) / 1000))
  expect(one).toEqual(two)
}

describe('a view that holds is worked out again', () => {
  it('when there are more screens, and not once the person moved it', async () => {
    const { sight, props, say, free, world } = await surface([board('a', 0)])
    await say({ all: true })
    props.boards = [board('a', 0), board('z', 3000)]
    await sight.rest()
    same(sight.camera, goTo({ all: true }, { world: world(), free: free() }))
    await sight.drag(20, 0)
    const { zoom } = sight.camera
    props.boards = [board('a', 0), board('z', 3000), board('b', 1500)]
    await sight.rest()
    expect(sight.camera.zoom).toBe(zoom)
  })
  it('when its bar comes, whose room it keeps', async () => {
    const { sight, props, node, say, free, world } = await surface([board('a', 0), board('z', 3000)], 800, 400)
    await say({ boards: ['a'] })
    const bare = { ...sight.camera }
    props.selected = 'a'
    node.slots.bar = [{ type: 'Button', props: {} }]
    await sight.rest()
    const over = goTo({ boards: ['a'] }, { world: world(), free: free(), selected: ['a'], bar: 40 })
    expect(over?.zoom).toBeLessThan(bare.zoom)
    same(sight.camera, over)
    node.slots.bar = []
    props.selected = null
    await sight.rest()
    same(sight.camera, over)
  })
})

describe('with no view that holds', () => {
  it('the middle of what was free stays the middle, also when the inset changes with the box', async () => {
    const { sight, props, say, free, world } = await surface([board('a', 0, 1000)])
    await say({ by: 1 })
    const [was, before] = [{ ...sight.camera }, free()]
    props.inset = { bottom: 100 }
    await sight.page(800, 300)
    same(sight.camera, resized(was, before, free(300), world()))
  })
  it('nothing moves when only the inset does', async () => {
    const { sight, props, say, free, world } = await surface([board('a', 0, 1000)])
    await say({ by: 1 })
    const was = { ...sight.camera }
    props.inset = { bottom: 100 }
    await sight.rest()
    same(sight.camera, was)
    // Then the box, from there.
    const before = free()
    await sight.page(700)
    same(sight.camera, resized(was, before, free(400, 700), world()))
  })
})
