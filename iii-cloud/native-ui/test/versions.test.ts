/** What is where: every commit of a project across its environments. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, read, tagged, type Worker, worker } from './fake'
import { world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(w: Worker = worker(world()), params: Record<string, string> = {}, options = {}) {
  host = await app(w, options)
  await host.mount('versions', params)
  await host.tick(200)
  return w
}
/** What a screen reader says of each cell of a commit. */
const row = (sha: string): string[] =>
  tagged(host, `at:${sha}:`).map((env) => String(host.prop(`at:${sha}:${env}`, 'a11yLabel')))

describe('by project', () => {
  it('begins with the one that has something to take up, and says how many', async () => {
    await open()
    expect(tagged(host, 'board:')).toEqual(['shop', 'courier', 'docs', 'support'])
    expect(read(host, 'board:shop')[0]).toBe('shop has 5 commits waiting on staging')
  })
  it('says what each environment has of each commit', async () => {
    await open()
    expect(row('b27e0d4')).toEqual([
      'production doesn’t have it yet',
      'staging serves this commit',
      'dev doesn’t have it yet',
    ])
    expect(row('8f3c1aa')).toEqual(['production gets it now', 'staging has it', 'dev doesn’t have it yet'])
    expect(row('51ad9c0')).toEqual(['production serves this commit', 'staging has it', 'dev has it'])
  })
  it('opens GitHub’s own page for the way up, and changes nothing', async () => {
    const opened: string[] = []
    const w = await open(worker(world()), {}, { ui: { openUrl: (url: string) => opened.push(url) > 0 } })
    await host.press('take:shop')
    expect(opened).toEqual(['https://github.com/acme/shop/compare/main...staging'])
    expect(called(host, 'iii-cloud::promote')).toEqual([])
    expect(w.cloud.writes).toEqual([])
  })
  it('shows one project when it is asked for', async () => {
    await open(worker(world()), { project: 'courier' })
    expect(tagged(host, 'board:')).toEqual(['courier'])
    expect(tagged(host, 'by')).toEqual([])
  })
  it('says what serves where the commits can’t be read, or there is no repository', async () => {
    const w = worker(world())
    w.cloud.refused['cour-prod/commits'] = { status: 403, code: 'FORBIDDEN', message: 'x' }
    w.cloud.projects[3].repository = null
    await open(w)
    expect(read(host, 'no-commits:courier')).toEqual([
      'Couldn’t read its commits: Your role in the team doesn’t allow it',
      'production: Keep the route history in memory',
      'staging: Show the courier’s photo',
    ])
    expect(read(host, 'no-commits:docs')[0]).toBe('It has no repository: its code is sent to it')
  })
})

describe('by environment', () => {
  it('puts every project’s production together', async () => {
    await open()
    await host.select('by', 1)
    expect(tagged(host, 'name:')).toEqual(['production', 'staging', 'dev'])
    const production = read(host, 'name:production')
    expect(production).toEqual(expect.arrayContaining(['shop', 'Split the address form', '#214', '#212']))
  })
})

describe('on a desk', () => {
  it('has the same columns for every project, and what to take beside them', async () => {
    host = await app(worker(world()), { env: DESK })
    await host.mount('root')
    await host.tick(200)
    await host.select('tab', 1)
    await host.tick(200)
    expect(read(host, 'take').slice(0, 4)).toEqual([
      'SHOP, STAGING TO PRODUCTION',
      '5 commits to take',
      'Round the totals',
      'Mira,',
    ])
    expect(read(host, 'odd')).toEqual(['ALSO NOT THE SAME', 'courier’s #57 isn’t on staging'])
    // Its button is in the panel, once.
    expect(tagged(host, 'take:')).toEqual(['shop'])
  })
  it('has no panel when production lacks nothing', async () => {
    const w = worker(world())
    w.cloud.projects = [w.cloud.projects[0]]
    host = await app(w, { env: DESK })
    await host.mount('root')
    await host.tick(200)
    await host.select('tab', 1)
    await host.tick(200)
    expect(tagged(host, 'take')).toEqual([])
    expect(tagged(host, 'board:')).toEqual(['courier'])
  })
})
