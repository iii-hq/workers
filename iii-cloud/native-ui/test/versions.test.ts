/** What is where: every commit of a project across its environments. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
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
  it('opens the pull request with what the screen showed, then leads to it', async () => {
    const w = await open()
    await host.press('take:shop')
    await host.tick(100)
    // Staging runs the newest commit of its branch: the branch itself goes up.
    expect(called(host, 'iii-cloud::promote')).toEqual([
      { from_environment_id: 'shop-stg', to_environment_id: 'shop-prod' },
    ])
    expect(host.toasts.map((t) => t.text)).toEqual(['#31 is open on GitHub'])
    expect([host.prop('take:shop', 'text'), host.opened]).toEqual(['Pull request #31', []])
    await host.press('take:shop')
    expect(host.opened).toEqual(['https://github.com/acme/shop/pull/31'])
    expect(called(host, 'iii-cloud::promote')).toHaveLength(1)
    expect(w.cloud.writes).toEqual([])
  })
  it('leaves out what came to the branch after what its environment runs', async () => {
    const w = worker(world())
    w.cloud.commits['shop-stg'].unshift(['99e01ab', 'Not on staging yet', 'Mira'])
    await open(w)
    await host.press('take:shop')
    expect(called(host, 'iii-cloud::promote')).toMatchObject([{ commit: 'b27e0d4' }])
  })
  it('says why there is none, and leaves GitHub’s own page', async () => {
    const w = worker(world())
    w.more['iii-cloud::promote'] = () => {
      throw new HostError('NO_FOLDER', 'This project’s code isn’t on this machine.')
    }
    await open(w)
    await host.press('take:shop')
    await host.tick(100)
    expect(read(host, 'take:shop:failed')).toEqual([
      'It couldn’t be opened from here: This project’s code isn’t on this machine',
    ])
    expect(host.prop('take:shop', 'text')).toBe('Open it on GitHub')
    await host.press('take:shop')
    expect(host.opened).toEqual(['https://github.com/acme/shop/compare/main...staging'])
  })
  it('opens GitHub’s own page where the worker can’t do it', async () => {
    await open(worker(world(), { without: new Set(['iii-cloud::promote']) }))
    await host.press('take:shop')
    expect(host.opened).toEqual(['https://github.com/acme/shop/compare/main...staging'])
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
