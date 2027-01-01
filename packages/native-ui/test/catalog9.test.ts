/** Catalogue 9 (a live screen under a bar, in a grid and beside a conversation): the schema, then an app that declares none of it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createTestHost, type TestHost } from '../src/testing/index.mjs'
import { fixture, mounted, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const type = (name: string) => catalog.types.find((t: { name: string }) => t.name === name)
const tags = (name: string) =>
  Object.fromEntries(type(name).props.map((p: { name: string; tag: number }) => [p.name, p.tag]))
const log = (h: TestHost) => (h.prop('log', 'text') as string | undefined) ?? ''
const warned = (h: TestHost) =>
  h.logs
    .filter((l) => l.level === 'warn')
    .map((l) => l.message)
    .sort()

describe('what catalogue 9 adds to the schema', () => {
  it('props at the end of two types and an event, whose defaults ask for nothing new', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(9)
    expect(tags('RemoteScreen')).toMatchObject({ foot: 27, mark: 28 })
    expect(tags('Image')).toMatchObject({ mark: 25 })
    for (const name of ['RemoteScreen', 'Image']) {
      const all = Object.values(tags(name))
      expect(all, name).toEqual(all.map((_, i) => 16 + i))
    }
    expect(type('RemoteScreen').events).toContain('drag')
    expect(catalog.events.find((e: { tag: number }) => e.tag === 29)).toMatchObject({
      tag: 29,
      name: 'drag',
      args: ['way'],
    })
    expect(catalog.enums.dragWay).toEqual(['up', 'down'])
    expect(type('RemoteScreen').props.find((p: { name: string }) => p.name === 'foot').default).toBe(0)
    const open = catalog.protocol.requests.find((r: { name: string }) => r.name === 'chatOpen')
    expect(open).toMatchObject({ method: 35, args: { session: 'string', text: 'string?' } })
  })

  it('names only rules of a live screen that are there', () => {
    const named = [...JSON.stringify(catalog).matchAll(/remoteScreen\.([a-zA-Z]+)/g)].map(([, key]) => key)
    expect(new Set(named)).toEqual(new Set(['foot', 'drag']))
    for (const key of named) expect(catalog.remoteScreen, key).toHaveProperty(key)
  })
})

describe('iii.env.catalog', () => {
  it.each([1, 5, 8, 9, 10, 11])('is what the app draws: %i, once it said so', async (draws) => {
    const h = await mounted('screen9', { catalog: draws })
    expect(h.prop('draws', 'text')).toBe(`1 then ${draws}`)
  })

  it('is there for the first onEnv, which never tells of it: no change of the env touches it', async () => {
    const h = await mounted('screen9')
    expect(log(h)).toBe('')
    await h.env({ windowClass: 'wide' })
    expect(log(h)).toBe(`windowClass on ${catalog.catalogVersion}`)
    expect(h.prop('draws', 'text')).toBe(`1 then ${catalog.catalogVersion}`)
  })
})

describe('an app that declares less and asks', () => {
  it('uses the new pieces in an app that draws them, and nobody warns it', async () => {
    const h = await mounted('screen9')
    expect(h.ready?.catalog).toBe(1)
    expect(h.find('live').props).toMatchObject({ foot: 64, mark: [0.1, 0.2, 0.3, 0.4], events: ['drag'] })
    expect(h.prop('step', 'mark')).toEqual([0.1, 0.2, 0.3, 0.4])
    expect(warned(h)).toEqual([])
  })

  it('sends none of them to one that does not, and nobody warns it either', async () => {
    const h = await mounted('screen9', { catalog: 8 })
    const { props } = h.find('live')
    for (const name of ['foot', 'mark', 'events']) expect(props, name).not.toHaveProperty(name)
    expect(h.find('step').props).not.toHaveProperty('mark')
    expect(warned(h)).toEqual([])
  })

  it("is warned where it uses a piece all the same, and always of what is a widget's", async () => {
    const widget = "native-ui: Widget is for a widget's view: declare the widget in defineApp({ widgets })"
    expect(warned(await mounted('asked9'))).toEqual([widget])
    expect(warned(await mounted('asked9', { catalog: 8 }))).toEqual([
      expect.stringContaining('RemoteScreen.foot is catalogue 9'),
      widget,
    ])
  })

  it('is warned as before when it never asks, whatever the app draws', async () => {
    for (const draws of [8, 9]) {
      const h = await mounted('undeclared9', { catalog: draws })
      expect(warned(h).map((l) => l.split(' is catalogue 9')[0])).toEqual(
        ['Image.mark', 'RemoteScreen.foot', 'RemoteScreen.mark', 'RemoteScreen.onDrag'].map((n) => `native-ui: ${n}`),
      )
    }
  })
})

describe('a finger that scrolls the page', () => {
  it('says its way', async () => {
    const h = await mounted('screen9')
    await h.drag('live', 'up')
    await h.drag('live', 'down')
    expect(log(h)).toBe('drag up, drag down')
  })

  it('is no finger where the screen is only shown, nor on another piece', async () => {
    const h = await mounted('screen9')
    await expect(h.drag('shown', 'up')).rejects.toThrow('is only shown (mode view)')
    await expect(h.drag('step', 'up')).rejects.toThrow('is a Image')
    await expect(h.drag('live', 'left' as 'up')).rejects.toThrow('is not up or down')
  })
})

describe('iii.chat.open with a text', () => {
  it('has it in the request; without one, or with null, it is as it was', async () => {
    const h = await mounted('screen9', { ui: { chat: (asked) => 'text' in asked } })
    for (const tag of ['ask', 'none', 'empty']) await h.press(tag)
    expect(h.chats).toEqual([{ session: 's7', text: 'Look at step 3' }, { session: 's7' }, { session: 's7' }])
    expect(log(h)).toBe('ask true, none false, empty false')
    expect(warned(h)).toEqual([])
  })

  it.each([
    8, 9,
  ])('refuses one that is no text for a field, and sends nothing (an app that draws %i)', async (draws) => {
    const h = await mounted('screen9', { catalog: draws })
    for (const tag of ['blank', 'long', 'number']) await h.press(tag)
    expect(log(h)).toBe('blank invalid, long invalid, number invalid')
    expect(h.requests).toEqual([])
  })

  // An older app would open the conversation without the text and say that it did.
  it('sends none to an app that draws catalogue 8: unsupported at once', async () => {
    const h = await mounted('screen9', { catalog: 8 })
    await h.press('ask')
    expect(log(h)).toBe('ask unsupported')
    expect(h.requests).toEqual([])
    expect(h.chats).toEqual([])
    // Without a text it is what it always was.
    await h.press('none')
    expect(h.chats).toEqual([{ session: 's7' }])
  })

  it('is checked by the app too', async () => {
    const chatOpen = catalog.protocol.requests.find((r: { name: string }) => r.name === 'chatOpen').method
    const texts = ['Look', null, ' ', 'a'.repeat(32_001), 3]
    const sent = async (draws: number) => {
      const h = await createTestHost({ bundle: await fixture('screen9'), catalog: draws, rawRequests: true })
      await h.mount('raw')
      for (const text of texts)
        await h.emitObserved('demo::on-raw', { method: chatOpen, args: { session: 's7', text } })
      return h
    }
    const now = await sent(9)
    expect(log(now)).toBe('raw true, raw true, raw true, raw invalid, raw invalid')
    // One that doesn't know the text opens the conversation without it.
    const old = await sent(8)
    expect(old.chats).toEqual(texts.map(() => ({ session: 's7' })))
  })
})
