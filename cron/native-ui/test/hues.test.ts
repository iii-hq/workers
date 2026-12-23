import { describe, expect, it } from 'vitest'
import type { Schedule } from '../src/model/api'
import { HUES, huesOf, type Kept } from '../src/model/hues'
import { ALL, listing } from './data'

const all = listing().schedules
const coloured = all.filter((s) => s.id !== 'poll')
/** The colors as a device that keeps them sees them, one listing after another. */
function seen(listings: (readonly Schedule[])[]): ReadonlyMap<string, string>[] {
  let kept: Kept = {}
  return listings.map((schedules) => {
    const answer = huesOf(schedules, kept)
    kept = answer.kept
    return answer.hues
  })
}

describe('colors', () => {
  it('never say that something went wrong', () => {
    const many = Array.from({ length: 30 }, (_, i) => ({ ...all[1], id: `x${i}`, name: `Job ${i}` }))
    for (const hue of huesOf(many).hues.values()) expect(HUES).toContain(hue)
    expect(HUES).not.toContain('rose')
  })

  it('of the others stay when a schedule comes or goes', () => {
    const without = coloured.filter((s) => s.id !== 'sweep')
    const [before, added, removed] = seen([without, coloured, coloured.filter((s) => s.id !== 'inventory')])
    for (const s of without) expect(added.get(s.id), s.id).toBe(before.get(s.id))
    for (const s of coloured) if (s.id !== 'inventory') expect(removed.get(s.id), s.id).toBe(added.get(s.id))
  })

  it('differ while there are enough, and none for what fires all the time', () => {
    const { hues } = huesOf(all)
    expect(hues.get('poll')).toBe('none')
    const five = ['inventory', 'backup', 'cleanup', 'digest', 'invoices']
    expect(new Set(five.map((id) => huesOf(listing(five).schedules).hues.get(id))).size).toBe(5)
    expect(ALL.length).toBeGreaterThan(5)
  })

  it('are the same after a restart, with the memory or without it', () => {
    const first = huesOf(all)
    // A worker that comes back has new ids, in another order.
    const again = [...all].reverse().map((s) => (s.origin === 'saved' ? s : { ...s, id: `new-${s.id}` }))
    for (const kept of [first.kept, {}]) {
      const after = huesOf(again, kept).hues
      for (const s of all) expect(after.get(s.origin === 'saved' ? s.id : `new-${s.id}`)).toBe(first.hues.get(s.id))
    }
  })
})

describe('colors on screen', () => {
  it('of the others stay when a schedule is made, also after the app is closed', async () => {
    const { app, cron } = await import('./fake')
    const world = cron({ ids: ALL.filter((id) => id !== 'digest') })
    let host = await app(world)
    await host.mount('root', {})
    await host.tick(300)
    const before = { ...(host.storage.get('hues') as Record<string, string>) }
    expect(Object.keys(before).length).toBeGreaterThan(4)
    await host.mount('new', { line: 'weekdays at 9, billing::run' })
    await host.tick(300)
    await host.press('save')
    await host.emitObserved('cron::on-schedule-changed', { id: 'digest', change: 'created' } as never)
    await host.tick(300)
    const after = host.storage.get('hues') as Record<string, string>
    for (const [key, hue] of Object.entries(before)) expect(after[key], key).toBe(hue)
    expect(Object.keys(after).length).toBe(Object.keys(before).length + 1)
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    world.ids = world.ids.filter((id) => id !== 'backup')
    host = await app(world, { storage })
    await host.mount('root', {})
    await host.tick(300)
    const again = host.storage.get('hues') as Record<string, string>
    for (const [key, hue] of Object.entries(again)) expect(after[key], key).toBe(hue)
    host.dispose()
  })
})
