/** One computer, live (D12). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, NOW, SANDBOX } from './data'
import { acme, acts, app, called, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function live(session: string, world: World = acme(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  await host.mount('live', { session })
  // As long as a person needs to go for a button that has just appeared.
  await host.tick(500)
  return world
}
const deck = () => host.deck.map((c) => [c.name, c.params])

describe('one computer, live', () => {
  it('only looks: the picture near where it was last pressed, or all of it', async () => {
    await live('c2')
    expect(read(host).slice(0, 2)).toEqual(['Sandbox', 'An agent clicked 8 s ago'])
    const screen = host.find('live').props as { mode: string; region: number[]; zoom: boolean }
    expect([screen.mode, screen.zoom]).toEqual(['view', true])
    expect(screen.region[2]).toBeLessThan(1)
    expect(host.prop('watching', 'text')).toBe('Only watching. Take control to click and type yourself.')
    await host.press('near')
    expect(host.prop('live', 'region')).toBeUndefined()
    expect(host.prop('near', 'text')).toBe('Larger')
    expect(called(host, 'computer::act')).toEqual([])
  })

  it('is watched by somebody who says for how long, and says it again', async () => {
    await live('c2')
    const { start, stop, frames } = host.prop('live', 'wire') as Record<string, { args: object; renewMs: number }>
    expect(start.args).toEqual({ session_id: '$session', viewer_id: '$viewer', lease_ms: 20_000 })
    expect(start.renewMs * 2).toBeLessThan(20_000)
    expect(stop.args).toEqual({ session_id: '$session', viewer_id: '$viewer' })
    expect(frames.args).toEqual({ session_id: '$session' })
    // A screen to look at takes nothing from a finger.
    expect(host.prop('live', 'wire')).not.toHaveProperty('input')
  })

  it('another computer under the same number gets a screen of its own', async () => {
    const world = await live('c3')
    const screen = () => host.find('live').id
    const first = screen()
    // It was off while the worker started again, and is open once more: the page heard of neither.
    world.sessions = world.sessions.map((s) => (s.session_id === 'c3' ? { ...s, name: 'Shelves' } : s))
    await host.emitObserved('computer::on-session-changed', { session_id: 'c3', what: 'name' } as never)
    await host.tick(100)
    expect(read(host)[0]).toBe('Shelves')
    expect(screen()).toBe(first)
    world.sessions = world.sessions.map((s) => (s.session_id === 'c3' ? { ...s, computer: 'c3-9' } : s))
    await host.emitObserved('computer::on-session-started', { session_id: 'c3' } as never)
    await host.tick(100)
    expect(screen()).not.toBe(first)
  })

  it('says that it goes nowhere, since when, and shows it', async () => {
    await live('c2')
    expect(host.prop('stuck-text', 'text')).toBe('Clicked here 3 times')
    await host.press('stuck')
    expect(deck().at(-1)).toEqual(['did', { computer: 'c2-1', act: ACTS[0].id }])
  })

  it('tells only what was done here', async () => {
    await live('c1')
    const rows = host.findAll({ type: 'ListRow' }).map((n) => [n.props?.title, n.props?.subtitle])
    expect(rows).toEqual([
      ['Typed into “Count”', 'The screen changed'],
      ['Typed into “Delivery”', 'The screen changed'],
      ['Pressed “Add a line”', 'The screen changed'],
    ])
    expect(visible(host, 'stuck')).toBe(false)
  })

  it('goes to the wheel, sideways, and back to the wall when it is stopped', async () => {
    await live('c3', acme(), { ui: { confirm: () => true } })
    await host.press('wheel')
    expect(deck().at(-1)).toEqual(['wheel', { session: 'c3' }])
    await host.back()
    await host.tick(500)
    await host.press('stop')
    expect(called(host, 'computer::sessions::stop')).toEqual([{ session_id: 'c3' }])
    await host.tick(100)
    expect(visible(host, 'gone')).toBe(true)
  })

  it('a computer that is not open any more', async () => {
    await live('c8')
    expect(read(host)).toContain('This computer is not open any more')
  })
})

it('typing leaves the pointer where it was, and the part of the screen that is shown', async () => {
  const world = acme()
  host = await app(world)
  await host.mount('live', { session: 'c2' })
  await host.tick(100)
  const before = [host.prop('live', 'point'), host.prop('live', 'region')]
  expect(before[0]).toMatchObject({ x: expect.any(Number), y: expect.any(Number), tone: 'attention' })
  expect(before).not.toContain(null)
  await acts(host, world, act(SANDBOX, NOW + 1000, { action: 'type', characters: 4 }))
  expect([host.prop('live', 'point'), host.prop('live', 'region')]).toEqual(before)
})
