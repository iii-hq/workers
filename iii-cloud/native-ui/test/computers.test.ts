/** The team's computers on screen: turning one on and off, going in, and making a new one. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { lasts } from '../src/model/became'
import { computer, type Farm, farm, giveComputers, sizes } from './computers'
import { app, called, DESK, hold, PHONE, read, TURNED, tagged, worker } from './fake'
import { at, iso, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  // Nothing here opens a page of iii cloud's.
  const opened = host.requests.filter((r) => /openUrl/i.test(String(r.method)))
  const all = JSON.stringify(host.tree())
  host.dispose()
  expect([exceptions, violations, opened]).toEqual([[], [], []])
  expect(all).not.toMatch(/https?:|wss?:|\bplan\b|upgrade|price|[$€]/i)
})
async function open(of: Partial<Farm> = {}, { env = {}, w = worker(world()), page = 'computers' } = {}) {
  giveComputers(w, farm(of))
  host = await app(w, { env })
  await host.mount(page, page === 'computers' ? {} : { team: 'team-acme' })
  await host.tick(400)
  return w
}
const there = (tag: string) => tagged(host, tag).length > 0
const writes = (w: { cloud: { writes: { method: string; path: string; body: unknown }[] } }) =>
  w.cloud.writes.map((x) => [x.method, x.path.replace('/teams/team-acme/', ''), x.body ?? null])
const said = () => host.toasts.map((t) => t.text)
const texts = (id: string) => read(host, `computer:pc-${id}`)

describe('the computers', () => {
  it('say which is on and since when, what each is and who goes in', async () => {
    await open()
    expect(host.prop('computers', 'subtitle')).toBe('Acme · 1 on, 1 off')
    expect(tagged(host, 'computer:')).toEqual(['pc-studio', 'pc-night-builds'])
    expect(texts('studio')).toEqual(
      expect.arrayContaining(['On since', 'studio', 'Medium, 4 GiB, 40 GiB of disk', 'Only you go in.', 'Turn off']),
    )
    expect(texts('night-builds')).toEqual(
      expect.arrayContaining(['Off', 'Large, 8 GiB, 60 GiB of disk', 'Leo’s: only Leo goes in.', 'Turn on']),
    )
    // The taller, the more memory; solid while it is on, and then a letter, 1.32 of its size tall on a phone.
    expect(Number(host.prop('tower:pc-studio', 'size'))).toBeCloseTo(72 / 1.32)
    expect(host.prop('tower:pc-night-builds', 'height')).toBe(88)
  })
  it('turns one on, and shows each of the four things it waits for', async () => {
    const of = farm()
    const w = await open(of)
    await host.press('on:pc-night-builds')
    await host.tick(300)
    expect(writes(w)).toEqual([['POST', 'computers/pc-night-builds/start', null]])
    expect(read(host, 'steps')).toEqual(['A machine for it', 'Its disk', 'iii on it', 'Its address'])
    expect(there('on:pc-night-builds')).toBe(false)
    // It stays where it was, and is read again by itself until it is on.
    Object.assign(of.computers[1], { state: 'running', step: undefined, started_at: iso(NOW + 6000) })
    await host.tick(6000)
    expect(tagged(host, 'computer:')).toEqual(['pc-studio', 'pc-night-builds'])
    expect([there('steps'), there('off:pc-night-builds')]).toEqual([false, true])
    expect(host.prop('computers', 'subtitle')).toBe('Acme · 2 on')
  })
  it('turns one off only when held, and only the one that was on the screen', async () => {
    const of = farm()
    const w = await open(of)
    await host.press('off:pc-studio')
    expect(writes(w)).toEqual([])
    // Somebody turned it off and on meanwhile: what runs on it now is another thing.
    of.computers[0].started_at = iso(at(0, 15, 11))
    await hold(host, 'off:pc-studio')
    await host.tick(200)
    expect([writes(w), said().at(-1)]).toEqual([[], 'studio was turned on again meanwhile. Nothing was sent.'])
    await hold(host, 'off:pc-studio')
    await host.tick(200)
    expect(writes(w)).toEqual([['POST', 'computers/pc-studio/stop', null]])
    expect(texts('studio')).toContain('Turning off')
  })
  it('copies how to go in, only of one this person may go into, that is on', async () => {
    await open({
      computers: [computer('studio'), computer('leo', { by: 'Leo' }), computer('off', { state: 'stopped' })],
    })
    expect(host.findAll('ssh')).toHaveLength(1)
    await host.press('copy')
    expect(host.clipboard.at(-1)).toBe('ssh studio-acme@ssh.acme.example')
    // Whether this person gave one isn't the worker's to know: it is said to all of them.
    expect(read(host, 'ssh-key')).toEqual(['It asks for your SSH key at iii cloud.'])
  })
  it('says why one didn’t start, and turns it on again', async () => {
    const failure = { code: 'COMPUTER_START_FAILED', message: 'It did not come up in time.', fix: 'Start it again.' }
    const w = await open({ computers: [computer('studio', { state: 'failed', failure })] })
    expect(read(host, 'failure')).toEqual(['It did not come up in time.'])
    // It may never have been on: nothing is promised of its files.
    expect(texts('studio')).not.toContain('Its files are there.')
    await host.press('on:pc-studio')
    await host.tick(200)
    expect(writes(w)).toHaveLength(1)
  })
  it('has no switch where this person may not, nor where the worker can’t', async () => {
    const no = { open: false, operate: false, update: false, delete: false }
    await open({ computers: [computer('studio', { can: no }), computer('b', { state: 'stopped', can: no })] })
    expect([there('off:'), there('on:'), there('ssh')]).toEqual([false, false, false])
    host.dispose()
    await open({}, { w: worker(world(), { without: new Set(['iii-cloud::api::write']) }) })
    expect([there('off:'), there('on:'), there('new')]).toEqual([false, false, false])
  })
  it('says what kept it off, and asks an owner where it is about more than this', async () => {
    const w = await open()
    w.cloud.refused['/start'] = { status: 409, code: 'PLAN_LIMIT_REACHED', message: 'Your plan has no room: upgrade.' }
    await host.press('on:pc-night-builds')
    await host.tick(200)
    expect(said().at(-1)).toBe('night-builds stays off: Ask an owner of the team')
    expect(there('on:pc-night-builds')).toBe(true)
  })
  it('says that there is none yet, and that a team may have none', async () => {
    await open({ computers: [] })
    expect(there('first')).toBe(true)
    host.dispose()
    await open({ computers: [], most: 0 })
    expect(read(host, 'none').join()).toContain('Ask an owner of the team')
    expect(there('first')).toBe(false)
  })
  it('has no way to one more where the team has all it may have, and says so', async () => {
    await open()
    expect([there('new'), there('no-more')]).toEqual([true, false])
    host.dispose()
    await open({ most: 2 })
    expect(there('new')).toBe(false)
    expect(read(host, 'no-more')).toEqual(['Acme has all 2 computers it may have. Ask an owner of the team.'])
  })
  it('says that this iii cloud has none, or that it couldn’t be read', async () => {
    const w = worker(world())
    w.cloud.refused['/computers'] = { status: 503, code: 'NOT_CONFIGURED', message: 'x' }
    await open({}, { w })
    expect(read(host, 'unread')[0]).toBe('This iii cloud has no computers')
    w.cloud.refused['/computers'] = { status: 503, code: 'UNAVAILABLE', message: 'x' }
    await host.press('retry')
    await host.tick(400)
    expect(read(host, 'unread')[0]).toBe('Couldn’t read the computers of Acme')
    delete w.cloud.refused['/computers']
    await host.press('retry')
    await host.tick(400)
    expect(tagged(host, 'computer:')).toHaveLength(2)
  })
  it('is opened from the first page, project or none', async () => {
    for (const [projects, at] of [
      [world().projects, 2],
      [[], 1],
    ] as const) {
      host = await app(giveComputers(worker(world({ projects: [...projects] }))), { ui: { actionMenu: () => at } })
      await host.mount('root')
      await host.tick(300)
      await host.press('more')
      expect(host.deck.at(-1)?.name).toBe('computers')
      if (projects.length) host.dispose()
    }
  })
  it('needs no project', async () => {
    await open({}, { w: worker(world({ projects: [] })) })
    expect(tagged(host, 'computer:')).toHaveLength(2)
  })
  it('stand side by side on a desk', async () => {
    await open({}, { env: DESK })
    expect(Number(host.prop('computer:pc-studio', 'width'))).toBeLessThan(500)
  })
  // Compose rounds each of them up to a whole dot, and each gap: a row that is full to its last dp breaks there.
  const dots = (dp: number, density: number) => Math.round(dp * density)
  // The page doesn't know how many dots a dp has: it is opened once for all of them.
  it.each([
    360, 372, 384, 393, 411, 412, 600, 673, 717, 753, 800, 841, 853, 884, 914, 1024, 1280,
  ])('have a dot to spare in a row, %i wide, at any number of dots a dp', async (width) => {
    const windowClass = width < 600 ? 'compact' : 'wide'
    const phone = windowClass === 'compact'
    await open({}, { env: { width, height: 900, windowClass } })
    const [one, room] = [Number(host.prop('computer:pc-studio', 'width')), width - (phone ? 32 : 48)]
    host.dispose()
    await open({}, { page: 'computer-new', env: { width, height: 900, windowClass } })
    const size = Number(host.prop('size:medium', 'width'))
    const n = Math.max(1, Math.floor((room + 16) / one))
    for (const density of [1, 1.5, 1.75, 2, 2.625, 2.75, 3, 3.5]) {
      const has = dots(room, density)
      expect(n * dots(one, density) + (n - 1) * dots(16, density), `${density}`).toBeLessThanOrEqual(has)
      if (phone) expect(3 * dots(size, density) + 2 * dots(8, density), `${density}`).toBeLessThanOrEqual(has)
    }
  })
})

describe('a new computer', () => {
  const make = (of: Partial<Farm> = {}, w = worker(world())) => open(of, { page: 'computer-new', w })
  it('is made as it was put together, once', async () => {
    const w = await make()
    expect(host.prop('make', 'enabled')).toBe(false)
    await host.type('name', 'Ana Box')
    await host.press('size:large')
    expect(read(host, 'size-said')).toEqual(['8 GiB, and up to 4 CPUs.'])
    await host.slide('disk', 60)
    await host.press('access:1')
    expect(host.prop('make', 'text')).toBe('Make ana-box')
    await host.press('make')
    await host.tick(300)
    expect(writes(w)).toEqual([['POST', 'computers', { name: 'ana-box', size: 'large', disk_gib: 60, access: 'team' }]])
  })
  it('is in reach while its name is typed, says what comes next, and leads to its card', async () => {
    await open({}, { env: PHONE })
    await host.press('new')
    await host.tick(300)
    // Under what scrolls, where the keyboard leaves it: at the end of the page it would be behind it.
    expect(read(host, 'foot').at(-1)).toBe('It starts by itself, and its files stay when it is off.')
    expect(JSON.stringify(host.findAll({ type: 'Scroll' }))).not.toContain('"make"')
    await host.type({ type: 'TextField' }, 'workshop')
    await host.press('make')
    await host.tick(300)
    expect(host.deck.map((c) => c.name)).toEqual(['computers'])
    expect(tagged(host, 'computer:')[0]).toBe('pc-workshop')
    expect(texts('workshop')).toContain('Starting')
    host.dispose()
    await open({}, { env: TURNED, page: 'computer-new' })
    expect(JSON.stringify(host.findAll({ type: 'Scroll' }))).toContain('"make"')
  })
  it('isn’t made with a name that can’t be, nor in a size that can’t be had', async () => {
    const full = { code: 'MACHINES_FULL', message: 'Every machine it may have is taken now.' }
    const w = await make({ sizes: sizes({ xlarge: full }) })
    await host.type('name', 'studio')
    expect(host.prop('name', 'error')).toBe('Acme has one with this name.')
    expect(host.prop('make', 'enabled')).toBe(false)
    await host.type('name', 'other')
    await host.press('size:xlarge')
    expect(read(host, 'size-said')[0]).toContain('Every machine it may have is taken now.')
    expect(host.prop('make', 'enabled')).toBe(false)
    expect(writes(w)).toEqual([])
  })
  it('says why iii cloud didn’t make it, and keeps what was written', async () => {
    const w = await make()
    w.cloud.refused['/computers'] = {
      status: 409,
      code: 'CONFLICT',
      message: 'A deploy needs the room. Try again when it has finished.',
    }
    await host.type('name', 'other')
    await host.press('make')
    await host.tick(300)
    expect(read(host, 'failed')).toEqual(['other isn’t made: A deploy needs the room. Try again when it has finished.'])
    expect(host.prop('name', 'value')).toBe('other')
  })
  it('isn’t asked again until it is known that there is none, and is the same one then', async () => {
    const w = await make()
    w.cloud.refused['/computers'] = { status: 502, code: 'BAD_GATEWAY', message: 'x' }
    await host.type('name', 'other')
    await host.press('make')
    await host.tick(300)
    expect(read(host, 'failed')[0]).toBe('No answer about other. It may have gone through.')
    expect([host.prop('make', 'text'), host.prop('make', 'enabled')]).toEqual([
      'No answer yet. Looking for up to 3 minutes.',
      false,
    ])
    w.cloud.refused = {}
    await host.tick(lasts())
    expect(read(host, 'failed')[0]).toBe('other isn’t made: it didn’t go through.')
    await host.press('make')
    await host.tick(300)
    const keys = called(host, 'iii-cloud::api::write').map((p) => p.idempotency_key)
    expect(keys).toHaveLength(2)
    expect(new Set(keys).size).toBe(1)
  })
  it('can’t be one too many', async () => {
    await make({ most: 2 })
    expect(read(host, 'full').join()).toContain('Acme has all 2 computers it may have. Ask an owner of the team.')
    expect(there('make')).toBe(false)
  })
})
