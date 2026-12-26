/** An environment whose own readings stop while the projects go on: what was counted last is right, and what is old is told. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, FOLD, PHONE, paths, read, tagged, type Worker, worker } from './fake'
import { LIVE, mended, watching, withHands } from './hands'
import { giveInside, inside } from './inside'
import { deployment, MINUTE, NOW } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const ROOMS = [
  ['a phone', PHONE],
  ['a foldable', FOLD],
  ['a desk', DESK],
] as const
const DOWN = { status: 503, code: 'DOWN', message: 'x' }
const PARTS = ['traffic', 'health', 'machines', 'machines/usage', 'logs', 'logs/histogram', 'deployments']
/** courier, well since #59 by a whole count of its own, with no agent on it. */
const well = () => withHands(giveInside(worker(mended(true, LIVE, 2)), inside()), () => [])
/** From now on each of its requests fails, the projects have counted that, and these readings are refused. */
function breaks(w: Worker, refused: readonly string[] = PARTS): void {
  const day = w.cloud.days['cour-prod']
  w.cloud.days['cour-prod'] = day.map((q, i) => (i >= day.length - 4 ? { ...q, errors: q.requests } : q))
  w.cloud.counted = NOW + MINUTE
  for (const p of refused) w.cloud.refused[`/cour-prod/${p}`] = DOWN
}
// That they are up is told by the projects, and stays true: only this isn't known.
const [RESTARTED, MEMORY] = ['when its workers restarted', 'how much memory they use']
const said = () => read(host).join(' | ')
const there = (tag: string) => tagged(host, tag).length > 0

describe('what fails while its own counts are refused', () => {
  it.each(ROOMS)('is said as it is by who saw it well before, on %s', async (_, env) => {
    const w = well()
    host = await app(w, { env })
    const first = await host.mount('root', {})
    await host.tick(1000)
    expect(said()).toContain('Six are well')
    await host.unmount(first)
    const page = await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    expect(read(host, 'trouble')).toEqual(['It is well'])
    breaks(w, ['traffic'])
    await host.tick(2 * MINUTE)
    // At once, for the projects count them too.
    expect(read(host, 'trouble')[0]).toMatch(/^(1 request in \d+ fails|Requests have failed since #59 came)$/)
    expect(said()).not.toMatch(/It is well|none failed/)
    expect(there('lost')).toBe(false)
    await host.tick(20 * MINUTE)
    expect(read(host, 'lost')).toEqual(['Couldn’t read how fast it answers', 'What is here was read', 'Try again'])
    await host.unmount(page)
    await host.mount('root', {})
    await host.tick(1000)
    expect(said()).not.toMatch(/Six are well/)
    expect(said()).toMatch(/courier.*(1 request in \d+ fails|Requests have failed since #59 came)/)
  })
  it('is what somebody reads who opens it only then', async () => {
    const w = well()
    breaks(w, ['traffic'])
    host = await app(w, { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    // By no count of its own: no number is said of it.
    expect(read(host, 'trouble')).toEqual(['Requests have failed since #59 came'])
  })
})

describe('what couldn’t be read of it for some minutes', () => {
  it.each(ROOMS)('is told by its name and its age, on %s, until it is read again', async (_, env) => {
    const w = well()
    host = await app(w, { env })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    expect(there('lost')).toBe(false)
    breaks(w)
    await host.tick(4 * MINUTE)
    expect(there('lost')).toBe(false)
    await host.tick(56 * MINUTE)
    const [text, age] = read(host, 'lost')
    for (const part of [RESTARTED, MEMORY, 'its machines', 'its deploys', 'how fast it answers'])
      expect(text).toContain(part)
    // The log of this quarter was never read: its own place says so.
    expect(said()).toContain('Couldn’t read the log')
    expect(age).toBe('What is here was read')
    expect(said()).not.toMatch(/It is well|none failed/)
    w.cloud.refused = {}
    await host.press('again')
    await host.tick(1000)
    expect(there('lost')).toBe(false)
  })
  it('is how many requests it had too, where nobody else has counted them since', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    // The projects answer, with an older count than its own.
    breaks(w, ['traffic'])
    w.cloud.counted = NOW - 20 * MINUTE
    await host.tick(20 * MINUTE)
    expect(read(host, 'lost')[0]).toBe('Couldn’t read how many requests it had and how fast it answers')
  })
  it('names on its page what never answered too', async () => {
    const w = well()
    for (const p of ['machines/usage', 'health']) w.cloud.refused[`/cour-prod/${p}`] = DOWN
    host = await app(w, { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(6000)
    expect(read(host, 'lost')).toEqual([`Couldn’t read ${RESTARTED} and ${MEMORY}`, 'Try again'])
  })
  it('is said in each empty row of a desk, and in none that was read', async () => {
    const w = well()
    w.cloud.refused['/cour-prod/machines/usage'] = DOWN
    host = await app(w, { env: DESK })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(6000)
    for (const g of ['app', 'live', 'iii', 'iii-cron']) expect(read(host, `group:${g}`)).toContain('not read')
    expect(read(host, 'state')).toContain('It is well')
    w.cloud.refused = {}
    await host.press('again')
    await host.tick(1000)
    expect(said()).not.toContain('not read')
  })
  it('is on its other pages too', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('machines', { id: 'cour-prod' })
    await host.tick(1000)
    breaks(w, ['machines/usage', 'health'])
    await host.tick(10 * MINUTE)
    expect(read(host, 'lost')[0]).toBe(`Couldn’t read ${RESTARTED} and ${MEMORY}`)
  })
  it('and only what that page tells: how it runs isn’t what its values are about', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('values', { id: 'cour-prod' })
    await host.tick(1000)
    breaks(w, ['traffic', 'health', 'variables'])
    await host.tick(10 * MINUTE)
    expect(read(host, 'lost')[0]).toBe('Couldn’t read its values')
  })
  it('is beside the others on a foldable too', async () => {
    const w = well()
    host = await app(w, { env: FOLD })
    await host.mount('root', {})
    await host.tick(1000)
    await host.press('env:cour-prod')
    await host.tick(1000)
    expect(there('lost')).toBe(false)
    breaks(w)
    await host.tick(20 * MINUTE)
    expect(read(host, 'lost')[0]).toContain(RESTARTED)
  })
  it('is no news of who changed what: what came after a change isn’t told of it', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('activity', { project: 'courier' })
    await host.tick(1000)
    expect(there('lost')).toBe(false)
    expect(read(host, 'activity-title')).toEqual(['It failed for 1 hour, and works again'])
    breaks(w, ['traffic', 'deployments'])
    await host.tick(20 * MINUTE)
    expect(read(host, 'lost')[0]).toMatch(/^Couldn’t read how many requests it had/)
    // How it is now comes from the projects, that count on.
    expect(read(host, 'activity-title')).toEqual([expect.stringMatching(/^It began /)])
    expect(said()).not.toMatch(/works again/)
  })
  it('has the agents and the commits in it, on their own pages', async () => {
    const w = well()
    const answers = w.more['iii-cloud::handoffs']
    w.more['iii-cloud::handoffs'] = () => ({ handoffs: [watching()] })
    host = await app(w, { env: PHONE })
    const agents = await host.mount('agents', {})
    await host.tick(1000)
    expect(there('lost')).toBe(false)
    w.more['iii-cloud::handoffs'] = () => {
      throw new HostError('TIMEOUT', 'x')
    }
    await host.tick(10 * MINUTE)
    expect(read(host, 'lost')[0]).toBe('Couldn’t read the agents')
    w.more['iii-cloud::handoffs'] = answers
    await host.unmount(agents)
    await host.mount('versions', { project: 'courier' })
    await host.tick(1000)
    expect(there('lost')).toBe(false)
    for (const id of ['cour-prod', 'cour-staging']) w.cloud.refused[`/${id}/commits`] = DOWN
    await host.tick(10 * MINUTE)
    expect(read(host, 'lost')[0]).toBe('Couldn’t read its commits')
  })
  it('is no part of a week that is told whole', async () => {
    host = await app(well(), { env: PHONE })
    await host.mount('week', {})
    await host.tick(2000)
    expect(read(host, 'week-title')[0]).toMatch(/^\d+ went live$/)
    host.dispose()
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('week', {})
    await host.tick(2000)
    // Where nothing went up since, nothing is asked.
    w.cloud.deployments['cour-prod'].unshift(
      deployment({ env: 'cour-prod', n: 60, by: 'Leo', sha: 'c0ffee1', message: 'One more', asked: NOW, took: 200 }),
    )
    breaks(w, ['deployments'])
    await host.tick(40 * MINUTE)
    expect(read(host, 'week-title')[0]).toMatch(/^At least \d+ went live$/)
    expect(read(host, 'week-text')).toEqual(['Couldn’t read courier production'])
  })
  it('is said once where its whole team can’t be read', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    breaks(w)
    w.cloud.refused['/projects/summary'] = DOWN
    await host.tick(20 * MINUTE)
    expect([there('silent'), there('lost')]).toEqual([true, false])
  })
})

describe('its own counts', () => {
  it('are asked for once the projects have newer ones, and don’t change the steps of a chart at every count', async () => {
    const w = well()
    host = await app(w, { env: PHONE })
    await host.mount('root', {})
    await host.tick(1000)
    const asked = () => paths(host).filter((p) => p.includes('/cour-prod/traffic')).length
    // In their turn: every five minutes.
    let before = asked()
    await host.tick(4 * MINUTE)
    expect(asked()).toBe(before)
    w.cloud.counted = NOW + MINUTE
    await host.tick(1000 * 40)
    expect(asked()).toBe(before + 1)
    // One that stays behind is asked once a minute, and no oftener.
    before = asked()
    await host.tick(5 * MINUTE)
    expect(asked() - before).toBeLessThanOrEqual(5)
  })
})
