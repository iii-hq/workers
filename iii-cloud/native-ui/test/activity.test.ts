/** Who changed what in a project, on screen: the record, what broke beside it, one person's changes, and older ones. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { olderActs, recorded, wrote } from './acts'
import { app, called, DESK, FOLD, hold, read, tagged, worker } from './fake'
import { giveInside, type Inside, inside } from './inside'
import { at, type Json, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(
  of: Partial<Inside> = {},
  params: Record<string, string> = { project: 'courier' },
  env = {},
  ui = {},
) {
  host = await app(giveInside(worker(world()), { ...inside(), record: recorded(), ...of }), { env, ui })
  await host.mount('activity', params)
  await host.tick(600)
}
const there = (tag: string) => tagged(host, tag).length > 0
const said = () => tagged(host, 'say:').map((id) => host.prop(`say:${id}`, 'text'))
const RECORD = '/teams/team-acme/projects/courier/activity'
const asked = () => called(host, 'iii-cloud::api').filter((p) => p.path === RECORD && !(p.query as Json)?.type)

describe('who changed what', () => {
  it('begins with how it began, and has each change under it', async () => {
    await open()
    expect(read(host, 'activity-title')).toEqual(['It began 16 minutes after Leo’s #57'])
    expect(read(host, 'activity-text')).toEqual(['tracker keeps running out of memory in production'])
    expect(said().slice(0, 5)).toEqual([
      'tracker keeps running out of memory',
      '#57 went live',
      'Stopped staging',
      '#56 went live',
      'timeout_ms 10000 → 8000',
    ])
    expect(read(host, 'after')).toEqual(['16 minutes after Leo’s #57'])
    expect(read(host)).toContain('then it failed')
    expect(read(host)).toContain('http, settings version 9')
  })
  it('shows one person’s, or the keys’, and what broke stays', async () => {
    await open()
    expect(tagged(host, 'by:')).toEqual(['all', 'user-ana', 'user-leo', 'user-mira', 'keys'])
    await host.press('by:keys')
    expect(said()).toEqual(['tracker keeps running out of memory', 'Restarted app'])
    await host.press('by:user-leo')
    expect(said().slice(0, 3)).toEqual(['tracker keeps running out of memory', '#57 went live', 'Stopped staging'])
    expect(said()).not.toContain('#56 went live')
    // Again: everybody's.
    await host.press('by:user-leo')
    expect(said().length).toBeGreaterThan(5)
  })
  it('leads to the version, the settings and the environment as it was then', async () => {
    await open()
    const top = () => [host.deck.at(-1)?.name, host.deck.at(-1)?.params]
    await host.press('say:trouble cour-prod')
    expect(top()).toMatchObject(['env', { id: 'cour-prod' }])
    await host.press('say:dep-cour-prod-57')
    expect(top()).toEqual(['deploy', { env: 'cour-prod', id: 'dep-cour-prod-57' }])
    await host.press(`say:act config.apply cour-prod ${at(-1, 15)}`)
    expect(top()).toEqual(['config', { id: 'cour-prod' }])
    await host.press('closer')
    expect(top()[0]).toBe('env')
  })
  it('goes on to the older ones, and says where they end', async () => {
    await open({ record: [...recorded(), ...olderActs(70)] })
    const n = said().length
    expect(there('the-end')).toBe(false)
    await host.press('older')
    await host.tick(600)
    expect(asked().at(-1)?.query).toEqual({ cursor: '50' })
    expect(there('older')).toBe(false)
    expect(there('the-end')).toBe(true)
    expect(said().length).toBeGreaterThanOrEqual(n)
  })
  it('keeps what it has when the older ones can’t be read, and says why', async () => {
    let fails = false
    const w = worker(world())
    giveInside(w, { ...inside(), record: [...recorded(), ...olderActs(70)] })
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p: Json, h: TestHost) => {
      if (fails && p.path === RECORD) throw new HostError('IIICLOUD_OFFLINE', 'iii cloud can’t be reached')
      return api(p, h)
    }
    host = await app(w)
    await host.mount('activity', { project: 'courier' })
    await host.tick(600)
    fails = true
    const before = said()
    await host.press('older')
    await host.tick(300)
    expect(read(host, 'older-failed').join()).toContain('Couldn’t read them')
    expect(said()).toEqual(before)
    fails = false
    await host.press('older')
    await host.tick(600)
    expect(there('older-failed')).toBe(false)
    expect(there('the-end')).toBe(true)
  })
  it('says that it couldn’t be read, and reads it when asked', async () => {
    let fails = true
    const w = worker(world())
    giveInside(w, { ...inside(), record: recorded() })
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p: Json, h: TestHost) => {
      if (fails && p.path === RECORD) throw new HostError('IIICLOUD_OFFLINE', 'iii cloud can’t be reached')
      return api(p, h)
    }
    host = await app(w)
    await host.mount('activity', { project: 'courier' })
    await host.tick(600)
    expect(there('record-failed')).toBe(true)
    fails = false
    await host.press('retry')
    await host.tick(600)
    expect(said()[1]).toBe('#57 went live')
  })
  it('says so where nobody did anything', async () => {
    const w = worker(world())
    w.cloud.deployments['docs-prod'] = []
    for (const e of w.cloud.projects.find((p) => p.id === 'docs')?.envs ?? [])
      Object.assign(e, { latest_deployment: null, current_deployment: null })
    host = await app(giveInside(w, { ...inside(), record: [] }))
    await host.mount('activity', { project: 'docs' })
    await host.tick(600)
    expect(read(host, 'activity-title')).toEqual(['Nobody changed anything yet'])
    expect([there('people'), there('the-end'), said()]).toEqual([false, false, []])
  })
  it('is another project’s with the button, and says when one isn’t here', async () => {
    await open({}, undefined, {}, { actionMenu: () => 1 })
    await host.press('switch')
    await host.tick(600)
    expect(host.prop('activity', 'title')).not.toBe('courier')
    host.dispose()
    await open({}, { project: 'gone' })
    expect(there('gone')).toBe(true)
  })
  it('never says a price, an address, nor what stands in a secret', async () => {
    await open({
      record: [
        wrote(NOW - 60_000, 'Ana', null, 'team.update', 'Moved the team to a bigger plan, $20 a month.'),
        {
          ...wrote(NOW - 90_000, 'Leo', null, 'team.invite', 'Invited mira@acme.example.'),
          actor: { type: 'user', id: 'u9', name: 'leo.long@acme.example' },
        },
        ...recorded(),
      ],
    })
    const all = read(host).join('\n')
    expect(all).not.toMatch(/\$|plan|month|@/)
    expect(all).toContain('A change of the team’s')
    expect(all).toContain('Invited somebody')
    expect(all).toContain('leo.long')
  })
  it('holds to go back, from the foot', async () => {
    await open()
    expect(read(host, 'foot').join()).toContain('Look closer')
    await hold(host, 'back:cour-prod')
    expect(
      called(host, 'iii-cloud::api::write')
        .map((p) => String(p.path))
        .join(),
    ).toMatch(/cour-prod\/.*rollback|deployments\/.*rollback/)
  })
})

describe('on a desk', () => {
  it('has the projects down the side, and who changed what beside the thread', async () => {
    await open({}, {}, DESK)
    expect(there('projects')).toBe(true)
    // The one that fails, since nobody said which.
    expect(host.prop('activity', 'title')).toBe('courier')
    await host.press('project:shop')
    await host.tick(600)
    expect(host.prop('activity', 'title')).toBe('shop')
    await host.press('project:courier')
    await host.tick(600)
    expect(there('hours')).toBe(true)
    await host.press('whose:user-ana')
    expect(said()).toEqual([
      'tracker keeps running out of memory',
      'timeout_ms 10000 → 8000',
      '3 values were set',
      '#54 went live',
      '#52 went live',
      '#44 went live',
    ])
  })
})
describe('on a fold', () => {
  it('has the thread alone, with what to do at its foot', async () => {
    await open({}, { project: 'courier' }, FOLD)
    expect(there('foot')).toBe(true)
    expect(there('projects')).toBe(false)
  })
})
