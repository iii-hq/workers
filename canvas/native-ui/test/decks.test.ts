/**
 * Two decks of one app: the library behind the app's own entry, and a canvas that a conversation opened in its Viewer.
 * Both stay mounted, one script runs them, and the computer shows one at a time.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP } from './fake'
import { checkout, only } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

const LATE = 'The engine is slow to answer. Still reading.'
/** The page as it is drawn, whatever holds its words. */
const drawn = (page: number) => JSON.stringify(host.tree(page))

/** The engine says that an observer is active only after a way there and back: here, when `confirm` runs. */
function farEngine(): { confirm: () => Promise<void> } {
  const inside = host as unknown as {
    subscriptions: Map<unknown, unknown>
    _respond: (id: number, ok: boolean, value: unknown) => unknown
  }
  const held: (() => void)[] = []
  const set = inside.subscriptions.set.bind(inside.subscriptions)
  const respond = inside._respond.bind(host)
  let observing = false
  inside.subscriptions.set = (key, value) => {
    observing = true
    return set(key, value)
  }
  inside._respond = (id, ok, value) => {
    if (!observing) return respond(id, ok, value)
    observing = false
    held.push(() => respond(id, ok, value))
  }
  return {
    confirm: async () => {
      for (const say of held.splice(0)) say()
      await host.settle()
    },
  }
}

describe('the library, with a canvas open in another deck', () => {
  it('control: alone, it is read', async () => {
    host = await app(only(checkout('draft')), { env: DESKTOP })
    const engine = farEngine()
    const root = await host.mount('root')
    await engine.confirm()
    await host.tick(6_000)
    expect(called(host, 'canvas::list')).toHaveLength(1)
    expect(drawn(root)).not.toContain(LATE)
  })

  it('is read too when the script begins again with both of them', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { env: DESKTOP })
    const engine = farEngine()
    const root = await host.mount('root')
    await host.mount('canvas', { id: w.canvases[0].id, alone: true } as never)
    await engine.confirm()
    await host.tick(10 * 60_000)
    expect(called(host, 'canvas::list')).toHaveLength(1)
    expect(drawn(root)).not.toContain(LATE)
  })

  it('hears what changes while the other one stays open', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { env: DESKTOP })
    const root = await host.mount('root')
    await host.mount('canvas', { id: w.canvases[0].id, alone: true } as never)
    w.canvases[0].title = 'Checkout, renamed'
    await changed(host, w.canvases[0].id, 'canvas')
    expect(drawn(root)).toContain('Checkout, renamed')
  })

  it('and is read under a page that says nothing of its deck', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { env: DESKTOP })
    const engine = farEngine()
    const root = await host.mount('root')
    await host.mount('canvas', { id: w.canvases[0].id } as never)
    await engine.confirm()
    await host.tick(6_000)
    expect(called(host, 'canvas::list')).toHaveLength(1)
    expect(drawn(root)).not.toContain(LATE)
  })
})
