/** The artifacts on a wide page: the picture has the room, and what was there to choose and to say is one touch away. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, itemOf, type Json, pressed, read, shown, WIDE, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const PULL = { repo: 'acme/shop', number: 482 }
/** An open foldable. */
const FOLD = { env: { windowClass: 'wide', width: 884, height: 1104 } }
async function open(options: Json = FOLD, w: World = world(), artifact = 1) {
  host = await app(w, options)
  await host.mount('artifact', { ...PULL, artifact })
  await host.settle()
}
const press = (tag: string) => pressed(host, tag)
const pictures = () => host.findAll('picture').map(({ props }) => [props?.weight, props?.width, props?.height ?? null])
const shapes = (w: World, width: number, height: number) => {
  w.shapes = new Proxy({}, { get: () => ({ width, height }) })
  return w
}

describe('an open foldable, 884 by 1104', () => {
  it('has nothing beside the picture, and it takes what the layout leaves', async () => {
    await open()
    expect(read(host).slice(0, 2)).toEqual([
      'Checkout with a slow warehouse',
      'Version 3 of 3, for the newest commit, #482',
    ])
    expect([shown(host, 'artifacts'), shown(host, 'versions'), shown(host, 'about')]).toEqual([false, false, false])
    // No height of its own: all of the page but for its bar and the one under it.
    await host.select('how', 1)
    expect(pictures()).toEqual([[1, -1, null]])
    expect(host.find('stage').props).toMatchObject({ width: -1, height: -1 })
    const [{ props }] = host.findAll('picture')
    expect([props?.fit ?? 'contain', props?.zoom]).toEqual(['contain', true])
    expect(host.findAll('bar')).toHaveLength(1)
  })

  it('before and after share the width', async () => {
    await open()
    expect(pictures()).toEqual([
      [1, -1, null],
      [1, -1, null],
    ])
    expect(read(host, 'stage')).toEqual(['Before', 'After, version 3'])
  })

  it('a small picture grows to twice its size, and no more', async () => {
    await open(FOLD, shapes(world(), 120, 90))
    expect(pictures()).toEqual([
      [0, 240, 180],
      [0, 240, 180],
    ])
    host.dispose()
    await open(FOLD, shapes(world(), 390, 844))
    expect(pictures()[0]).toEqual([1, -1, null])
  })

  it('the arrow beside the name has the other artifacts and the versions', async () => {
    await open()
    await press('choose')
    expect(host.prop('choose-sheet', 'title')).toBe('Artifacts of #482')
    expect(shown(host, 'versions')).toBe(true)
    await press('pick-3')
    expect(host.prop('choose-sheet', 'open')).toBe(false)
    expect(called(host, 'github::pr::artifact').at(-1)).toMatchObject({ artifact: 3 })
  })

  it('an older version says so over the picture', async () => {
    await open()
    await press('choose')
    await host.select(host.findAll({ type: 'Steps' })[0].id, 2)
    await host.settle()
    expect(host.prop('choose-sheet', 'open')).toBe(false)
    expect(read(host, 'older')[0]).toBe('This is version 1 of 3')
    await press('newest')
    expect(shown(host, 'older')).toBe(false)
  })

  it('has in one bar the pictures, what each is, and what was said', async () => {
    const w = world()
    const { talk } = itemOf(w, 482)
    const said = talk.find((e: Json) => e.kind === 'comment')
    talk.push({ ...said, id: 77, body: 'About Checkout with a slow warehouse: the lamp is cut.' })
    await open(FOLD, w)
    expect(read(host, 'caption')).toEqual(['The address stays, and the button stays on'])
    await press('frame-1')
    expect(read(host, 'caption')).toEqual(['It came back on the fourth try'])
    expect(host.prop('said', 'text')).toMatch(/^\d comments?$/)
    await press('said')
    expect(read(host, 'said-sheet').join(' ')).toContain('the lamp is cut.')
    await host.type('about', 'Better now.')
    await press('about-send')
    expect(called(host, 'github::pr::comment')[0].body).toContain('version 3:\n\nBetter now.')
  })

  it('only the picture: the bars go, and come back', async () => {
    await open()
    await press('only')
    expect(host.find({ type: 'Page' }).props?.topBar).toBe(false)
    expect([shown(host, 'bar'), shown(host, 'stage')]).toEqual([false, true])
    // It lies over the picture, so it has a ground of its own: no wider than the button, in the corner.
    const over = (type: string) =>
      host.findAll({ type }).filter((n) => host.findAll('all-of-it', { within: n.id }).length)
    expect(over('Card').map((c) => c.props?.padding)).toEqual([1])
    expect(over('Column').at(-1)?.props?.align).toBe('end')
    await press('all-of-it')
    expect(host.find({ type: 'Page' }).props?.topBar).not.toBe(false)
    expect(shown(host, 'bar')).toBe(true)
  })

  it('its text is in the menu, and leads back to the pictures', async () => {
    await open({
      ...FOLD,
      ui: { actionMenu: (m: unknown) => (m as Json).actions.findIndex((a: Json) => a.label === 'Read its text') },
    })
    await press('more')
    expect(shown(host, 'stage')).toBe(false)
    expect(host.findAll({ type: 'Markdown' }).length).toBeGreaterThan(0)
    await host.select('read', 0)
    expect(shown(host, 'stage')).toBe(true)
  })

  it('approves from there', async () => {
    await open()
    await press('approve')
    expect(called(host, 'github::pr::review')[0]).toMatchObject({ ...PULL, event: 'approve' })
  })

  it('a report to play with has all of it but the bar', async () => {
    await open(FOLD, world(), 2)
    expect(host.prop('report', 'weight')).toBe(1)
    expect([shown(host, 'only'), shown(host, 'bar'), shown(host, 'how')]).toEqual([false, true, false])
  })
})

describe('a wide window', () => {
  it('keeps the three side by side', async () => {
    await open(WIDE)
    expect([shown(host, 'artifacts'), shown(host, 'versions'), shown(host, 'about')]).toEqual([true, true, true])
    expect([shown(host, 'choose'), shown(host, 'said')]).toEqual([false, false])
    expect(pictures()).toEqual([
      [1, -1, null],
      [1, -1, null],
    ])
    await press('only')
    expect([shown(host, 'artifacts'), shown(host, 'about')]).toEqual([false, false])
  })
})
