/** A canvas on its first day: its screens come as outlines and are drawn one by one, and that can be seen again. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, changed, DESKTOP, PHONE } from './fake'
import { checkout, ends, only, type Stage, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const page = (name: string) => host.find({ type: 'Page' }).props?.[name]
const states = () =>
  (host.prop('surface', 'boards') as { state?: string; files?: unknown[] }[]).map((b) =>
    b.state === 'ready' || !b.state ? (b.files?.length ? 'picture' : 'empty') : b.state,
  )
const cursor = () => (host.prop('surface', 'cursor') as { board: string } | null | undefined)?.board ?? null

async function canvas(stage: Stage, env: object = DESKTOP): Promise<World> {
  const w = only(checkout(stage))
  host = await app(w, { env })
  await host.mount('canvas', { id: 'checkout' } as never)
  await host.tick(300)
  return w
}

describe('while its first screens are drawn', () => {
  it('has only them to look at, all of them, with the agent on the one it draws', async () => {
    await canvas('born')
    expect(page('subtitle')).toBe('Drawing, 1 of 4')
    expect(states()).toEqual(['picture', 'drawing', 'planned', 'planned'])
    expect(cursor()).toBe('addr')
    expect(host.prop('surface', 'view')).toMatchObject({ all: true })
    expect(['strip', 'side', 'find', 'watch'].some(has)).toBe(false)
  })
  it('shows all of them on a phone too, with what is on its way under them', async () => {
    await canvas('born', PHONE)
    expect(host.prop('surface', 'view')).toMatchObject({ all: true })
    expect(has('panel')).toBe(true)
  })
  it('takes a note all the same: then there is the place to write it', async () => {
    await canvas('born')
    await host.shortcut('n')
    expect(has('side')).toBe(true)
    await host.shortcut('n')
    expect(has('side')).toBe(false)
  })
  it('goes back to all of them when more are planned', async () => {
    const w = await canvas('born')
    const before = host.ops.length
    const [last] = w.canvases[0].scene.slice(-1)
    w.canvases[0].scene = [...w.canvases[0].scene, { ...last, id: 'extra', title: 'Receipt', x: last.x + 510 }]
    await changed(host, 'checkout', 'places')
    expect(states()).toHaveLength(5)
    expect(JSON.stringify(host.ops.slice(before))).toContain('{"all":true}')
  })
  it('says that they are being planned before there is one', async () => {
    const w = only({ ...checkout('born'), scene: [] })
    w.canvases[0].rounds[0].steps = []
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    expect(page('subtitle')).toBe('Planning its screens')
  })
  it('has everything a canvas has once they are drawn', async () => {
    const w = await canvas('born')
    ends(w, 'checkout', { addr: 'co-addr1', pay: 'co-pay1', done: 'co-done' })
    await changed(host, 'checkout', 'round')
    await host.tick(300)
    expect(states()).toEqual(['picture', 'picture', 'picture', 'picture'])
    expect(['strip', 'side', 'find', 'watch'].every(has)).toBe(true)
  })
})

describe('seen again', () => {
  it('goes from outlines to pictures, one screen after the other, and ends as it was', async () => {
    await canvas('drawn')
    await host.press('watch')
    expect(states()).toEqual(['planned', 'planned', 'planned', 'planned'])
    expect(cursor()).toBeNull()
    await host.tick(1100)
    expect(states()).toEqual(['drawing', 'planned', 'planned', 'planned'])
    // The lines go over nothing: its picture isn't there yet.
    expect((host.prop('surface', 'boards') as { files?: unknown[] }[]).every((b) => !b.files?.length)).toBe(true)
    expect(cursor()).toBe('cart')
    await host.tick(1100)
    expect(states()).toEqual(['picture', 'planned', 'planned', 'planned'])
    for (let i = 0; i < 7; i++) await host.tick(1100)
    expect(states()).toEqual(['picture', 'picture', 'picture', 'picture'])
    expect(cursor()).toBeNull()
    expect(host.prop('watch', 'enabled')).not.toBe(false)
  })
  it('follows the order they were drawn in', async () => {
    const w = only(checkout('drawn'))
    w.canvases[0].rounds[0].steps = ['pay', 'cart'].map((board) => ({ board, state: 'done' }))
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('watch')
    await host.tick(1100)
    expect(cursor()).toBe('pay')
  })
  it('isn’t offered once there are other rounds', async () => {
    await canvas('calm')
    expect(has('watch')).toBe(false)
  })
  it('leaves its place on a phone to a note: nothing was there before', async () => {
    await canvas('drawn', PHONE)
    expect(['hold', 'compare', 'watch-here'].some(has)).toBe(false)
    expect(host.prop('add-note', 'text')).toBe('Add a note')
    await host.press('add-note')
    await host.press('surface', 'pay', 0.4, 0.4)
    expect(has('words')).toBe(true)
  })
  it('gives the place back once something was there before', async () => {
    await canvas('done', PHONE)
    expect(has('hold')).toBe(true)
    expect(has('add-note')).toBe(false)
  })
  it('is in the menu on a phone', async () => {
    let actions: { label: string }[] = []
    host = await app(only(checkout('drawn')), {
      env: PHONE,
      ui: {
        actionMenu: (args) => {
          actions = (args as { actions: { label: string }[] }).actions
          return actions.findIndex((a) => a.label === 'Watch it again')
        },
      },
    })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('more')
    await host.settle()
    expect(states()).toEqual(['planned', 'planned', 'planned', 'planned'])
  })
})
