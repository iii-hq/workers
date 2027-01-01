/** What an environment keeps, on screen: the vaults, one of them, its password, its copies and the file with all of it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, paths, read, tagged, type Worker, worker } from './fake'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { bucket, kept, postgres, queue, store } from './machines'
import { aFile, LINK, nights } from './stores'
import { iso, type Json, MINUTE, NOW, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard, host.storage]).replaceAll(
    '"$item"',
    '',
  )
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
  // What opens the whole database is opened, and is nowhere.
  expect(all).not.toContain('signature')
  expect(all).not.toMatch(/[$€£]|\b(plan|bill\w*|paid|tier|price)\b/i)
})
const AT = iso(NOW - 3 * MINUTE)
interface Opening {
  stores?: Json[]
  of?: Inside
  env?: Json
  id?: string
  role?: string
  w?: Worker
  store?: string
  page?: string
}
async function open({
  stores,
  of = inside(),
  env = {},
  id = 'cour-prod',
  role,
  w,
  store,
  page = 'data',
}: Opening = {}) {
  if (stores) of.stores[id] = stores
  const by =
    w ??
    giveInside(
      worker(
        world(),
        role
          ? { status: status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role }] } }) }
          : {},
      ),
      of,
    )
  host = await app(by, { env })
  await host.mount(page, { id, ...(store ? { store } : {}) })
  await host.tick(400)
  return by
}
const there = (tag: string) => host.findAll(tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const sent = () =>
  called(host, 'iii-cloud::api::write').map((p) => [p.method, String(p.path).split('/resources/')[1], p.body])
const many = [postgres(AT, 9, 20), queue(AT, 128, 0), store('cache', 'state', ['tracker']), bucket(AT, 40)]

describe('what it keeps', () => {
  it('has a vault for each, how full it is, and says that nothing is wrong', async () => {
    await open()
    expect(host.prop('tabs', 'options')).toContain('Data')
    expect(read(host, 'data-title')).toEqual(['Nothing is close to full'])
    expect(read(host, 'vault:store-main')).toEqual(['Postgres', '640 MiB', '9 of 20 sessions open'])
    expect(host.prop('squares', 'a11yLabel')).toBe('9 of 20 sessions are open')
    expect(read(host, 'vault:store-default')).toEqual(['Redis', '128 MiB', 'of memory'])
  })
  it('has its squares no wider than their card, on a tablet of two columns too', async () => {
    const wide = (env: Json) => async () => {
      await open({ stores: many, env })
      const all = host.findAll('squares').flatMap((n) => Object.values(n.slots ?? {}).flat())
      const w = Math.max(...all.map((n) => Number(n.props?.width)))
      host.dispose()
      return w
    }
    expect(await wide({ ...DESK, width: 1210, height: 834 })()).toBeLessThan(220)
    expect(await wide(DESK)()).toBe(297)
    expect(await wide({ width: 320 })()).toBeLessThan(260)
    await open()
    expect(Object.values(host.find('squares').slots ?? {}).flat()[0].props?.width).toBe(297)
  })
  it('says the worst first, and marks it', async () => {
    await open({ stores: many })
    expect(read(host, 'data-title')).toEqual(['128 messages wait, and nobody takes them'])
    expect(read(host, 'data-why')).toEqual(['api and notify use it.'])
    expect(host.prop('vault:store-default', 'tone')).toBe('danger')
  })
  it('says when it will be close to full, if the day goes on like the one before', async () => {
    const w = giveInside(worker(world()), { ...inside(), stores: { 'cour-prod': [postgres(AT, 32, 60)] } })
    const answer = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) => {
      const said = answer(p, h) as { body: Json }
      if (!String(p.path).endsWith('/traffic')) return said
      const buckets = (said.body.buckets as Json[]).map((b, i, all) => ({
        ...b,
        requests: i > all.length / 8 && i < all.length / 5 ? 150 : 100,
        errors: 0,
      }))
      return { ...said, body: { ...said.body, buckets } }
    }
    await open({ w, env: DESK })
    expect(read(host, 'data-title')[0]).toMatch(/^Close to full in \d hours$/)
    expect(read(host, 'data-why')[0]).toContain('if they grow as the requests did the day before')
    expect(there('squares-soon')).toBe(true)
    expect(read(host, 'fact:peak')[1]).toMatch(/^about 4\d at$/)
  })
  it('draws room for a hundred sessions in steps of a tenth of a second', async () => {
    const of = inside()
    of.stores['cour-prod'] = [postgres(AT, 27, 100)]
    const stepBudgetMs = 100 * (Number(process.env.III_NATIVE_UI_BUDGET_SCALE) || 1)
    host = await app(giveInside(worker(world()), of), { stepBudgetMs })
    await host.mount('data', { id: 'cour-prod' })
    await host.tick(400)
    expect(host.failed).toBeNull()
    expect(host.prop('squares', 'a11yLabel')).toBe('27 of 100 sessions are open')
  })
  it('says how old what it read is, where it is old', async () => {
    await open({ stores: [postgres(iso(NOW - 180 * MINUTE), 9, 20)] })
    expect(read(host, 'data-title')).toEqual(['Nothing was close to full 3 hours ago'])
    expect(there('late')).toBe(true)
  })
  it('shows what a worker uses, and leaves it again', async () => {
    await open({ stores: many })
    await host.press('user:tracker')
    expect(read(host, 'user-says')[0]).toMatch(/^tracker uses Redis\./)
    expect(['main', 'cache'].map((s) => !!host.prop(`vault:store-${s}`, 'selected'))).toEqual([false, true])
    await host.press('user:tracker')
    expect(host.prop('user-says', 'visible')).toBe(false)
  })
  it('is empty, stopped, or can’t be read, and says which', async () => {
    await open({ stores: [] })
    expect(read(host, 'no-data')[0]).toBe('It keeps nothing')
    host.dispose()
    await open({ id: 'cour-stg', stores: kept(AT) })
    expect(read(host, 'data-title')).toEqual(['It is stopped, and what it keeps stays'])
    host.dispose()
    const w = giveInside(worker(world()))
    w.cloud.refused['/resources'] = { status: 503, code: 'DOWN', message: 'x' }
    await open({ w })
    expect(read(host, 'data-failed')).toEqual([
      'Couldn’t read what it keeps',
      'iii cloud has a problem of its own.',
      'Try again',
    ])
  })
})

describe('one of them', () => {
  it('opens on a phone, and is beside the others where there is room', async () => {
    await open()
    await host.press('vault:store-main')
    expect(host.deck.at(-1)).toMatchObject({ name: 'store', params: { id: 'cour-prod', store: 'store-main' } })
    host.dispose()
    for (const env of [FOLD, DESK]) {
      await open({ env })
      expect(read(host, 'store-title')).toEqual(['9 of 20 sessions open'])
      await host.press('vault:store-default')
      expect(read(host, 'store-title')).toEqual(['128 MiB of memory'])
      expect(read(host, 'store-text')).toEqual(['It lives in memory: no copy of it is kept.'])
      if (env === FOLD) host.dispose()
    }
  })
  it('says what is known of it, and whose the sessions are only where one worker comes in', async () => {
    await open({ page: 'store', store: 'store-main' })
    expect(read(host, 'fact:by')).toEqual(['Used by', 'api and database'])
    expect(read(host, 'fact:login')).toEqual(['The fullest login', '9 of 20'])
    host.dispose()
    await open({ page: 'store', store: 'store-main', stores: [postgres(AT, 9, 20, { used_by: ['api'] })] })
    expect(read(host, 'fact:login')).toEqual(['Of them, api', '9 of 20'])
  })
  it('that is somebody else’s says so, and what is missing', async () => {
    const theirs = store('old', 'database', ['api'], {
      mode: 'external',
      credentials: null,
      connection: [{ name: 'OLD_URL', status: 'missing' }],
    })
    await open({ page: 'store', store: 'store-old', stores: [theirs] })
    expect(read(host, 'store-title')).toEqual(['Postgres has no address'])
    expect(read(host, 'store-text')).toEqual(['OLD_URL isn’t set, so nobody finds it.'])
    for (const tag of ['change:store-old:old', 'export', 'copies']) expect(there(tag)).toBe(false)
  })
  it('that somebody removed meanwhile is said to be gone', async () => {
    await open({ page: 'store', store: 'store-x' })
    expect(there('no-store')).toBe(true)
  })
  it('that takes nothing more sends to an owner, and says nothing of why', async () => {
    await open({ page: 'store', store: 'store-main', stores: [postgres(AT, 9, 20, { read_only_since: AT })] })
    expect(read(host, 'store-text')).toEqual(['What is in it stays, and is still read. Ask an owner of the team.'])
  })
})

describe('its password', () => {
  const TAG = 'change:store-main:main'
  it('is changed on production by a hold, with what that does said before', async () => {
    await open({ page: 'store', store: 'store-main' })
    expect(read(host, 'changed')).toEqual(['changed 82 days ago'])
    expect(read(host, 'change-does')[0]).toMatch(
      /^api and database start again with the new one, on the version that serves now\. The old one works for 10 more minutes/,
    )
    await host.press(TAG)
    expect(sent()).toEqual([])
    await hold(host, TAG)
    expect(sent()).toEqual([['POST', 'store-main/rotate-credentials', { credential_id: 'login-main' }]])
    await host.tick(400)
    expect(said().at(-1)).toBe('Postgres gets a new password. The old one works until everybody has it.')
    expect(read(host, 'turn')).toEqual(['A new one is on its way to who uses it. Both work for now.'])
    expect(there(TAG)).toBe(false)
  })
  it('isn’t changed when somebody did meanwhile', async () => {
    const of = inside()
    await open({ of, page: 'store', store: 'store-main' })
    of.stores['cour-prod'] = [postgres(AT, 9, 20, { credentials: { rotated_at: AT, rotating: false } })]
    await hold(host, TAG)
    await host.tick(200)
    expect(sent()).toEqual([])
    expect(said()).toEqual(['Somebody changed Postgres’s password meanwhile. Nothing was sent.'])
  })
  it('that production comes in with too is held from staging as well, and says so', async () => {
    const shared = postgres(AT, 9, 20, {
      bindings: [
        { environment_id: 'cour-stg', alias: 'main', credential_id: 'login-main' },
        { environment_id: 'cour-prod', alias: 'main', credential_id: 'login-main' },
      ],
    })
    await open({ id: 'cour-stg', page: 'store', store: 'store-main', stores: [shared] })
    expect(read(host, 'change-does')[0]).toContain('courier production uses it too, and starts again.')
    await host.press(TAG)
    expect(sent()).toEqual([])
    await hold(host, TAG)
    expect(sent().length).toBe(1)
  })
  it('that an environment nobody here knows comes in with is held too: it may be production', async () => {
    const shared = postgres(AT, 9, 20, {
      bindings: [
        { environment_id: 'cour-stg', alias: 'main', credential_id: 'login-main' },
        { environment_id: 'not-in-the-list', alias: 'main', credential_id: 'login-main' },
      ],
    })
    await open({ id: 'cour-stg', page: 'store', store: 'store-main', stores: [shared] })
    await host.press(TAG)
    expect(sent()).toEqual([])
    await hold(host, TAG)
    expect(sent().length).toBe(1)
  })
  it('that didn’t reach everybody says that the old one works, and where to look', async () => {
    await open({
      page: 'store',
      store: 'store-main',
      stores: [postgres(AT, 9, 20, { rotation: { state: 'stalled' } })],
    })
    expect(read(host, 'store-title')).toEqual(['The new password didn’t reach everybody'])
    await host.press('its-deploys')
    expect(host.deck.at(-1)).toMatchObject({ name: 'env', params: { id: 'cour-prod', tab: 'deploys' } })
  })
  it('is an owner’s or an admin’s: nobody else has the button, nor the file', async () => {
    await open({ page: 'store', store: 'store-main', role: 'developer' })
    for (const tag of [TAG, 'export']) expect(there(tag)).toBe(false)
    expect(read(host, 'store-notes')[0]).toContain('Only an owner or an admin')
  })
  it('stands in a list with the others where there is room', async () => {
    await open({ env: DESK })
    expect(tagged(host, 'password:').filter((t, i, all) => all.indexOf(t) === i)).toEqual([
      'store-main:main',
      'store-default:default',
    ])
    expect(read(host, 'passwords')).toEqual(expect.arrayContaining(['api and database, changed 82 days ago']))
    expect(read(host, 'passwords-do')[0]).toMatch(
      /^Who uses one starts again with the new one, on the version that serves now\./,
    )
  })
})

describe('its copies', () => {
  it('says that none is made, where none is, and has no button for one', async () => {
    await open({ page: 'store', store: 'store-main' })
    expect(read(host, 'copies-off')).toEqual([
      'iii cloud makes no copies of it for now. A file you export is the only one there is.',
    ])
    expect(there('copy-now')).toBe(false)
  })
  it('has a layer for each of the last seven, and makes one now', async () => {
    const of = inside()
    of.stored.copies['store-main'] = nights([2.1, 2.08, 2.05, 2.03, 1.97, 1.94, 1.92, 1.9])
    await open({ of, page: 'store', store: 'store-main' })
    expect(tagged(host, 'copy:').length).toBe(7)
    expect(read(host, 'copies')).toEqual(expect.arrayContaining(['one a night, kept 7 days', '2.1 GiB']))
    await host.press('copy-now')
    expect(sent()).toEqual([['POST', 'store-main/backup', undefined]])
  })
  it('are the title of the page and come first, where the newest is of days ago', async () => {
    const order = () => {
      const all = JSON.stringify(host.tree())
      return all.indexOf('"copies"') < all.indexOf('vault:store-main')
    }
    for (const [env, ago, title, first] of [
      [{}, 15, 'The last copy is 15 days old', true],
      [DESK, 15, 'The last copy is 15 days old', true],
      [{}, 0, null, false],
    ] as const) {
      const of = inside()
      of.stored.copies['store-main'] = nights([2.1, 2.08], ago)
      await open({ of, env })
      expect(read(host, 'data-title')[0] === title).toBe(first)
      expect(order()).toBe(first)
      expect(read(host, 'copies').includes('there should be one a night')).toBe(first)
      expect(tagged(host, 'copies').length).toBe(1)
      host.dispose()
    }
    const of = inside()
    of.stored.copies['store-main'] = nights([2.1, 2.08], 15)
    await open({ of, page: 'store', store: 'store-main' })
    expect(read(host, 'store-title')).toEqual(['The last copy is 15 days old'])
    expect(there('copy-now')).toBe(true)
  })
  it('says when one couldn’t be made', async () => {
    const of = inside()
    of.stored.copies['store-main'] = nights([2.1])
    of.stored.copying = 'failed'
    await open({ of, page: 'store', store: 'store-main' })
    await host.press('copy-now')
    await host.tick(400)
    expect(said()).toEqual(['Postgres isn’t copied: the copy failed'])
  })
})

describe('the file with all of it', () => {
  const at = (state: string, more: Json = {}) => {
    const of = inside()
    of.stored.files['store-main'] = aFile(state, more)
    return { of, page: 'store', store: 'store-main' }
  }
  it('is asked for once, is being written, and can be stopped', async () => {
    await open({ page: 'store', store: 'store-main' })
    await host.press('export')
    await host.tick(400)
    expect(sent()).toEqual([['POST', 'store-main/exports', undefined]])
    expect(host.prop('export', 'text')).toBe('Writing the file')
    await host.press('drop-export')
    await host.tick(400)
    expect(sent()[1]).toEqual(['DELETE', 'store-main/exports/file-1', undefined])
    expect(host.prop('export', 'text')).toBe('Export it')
  })
  it('is there by itself once it is written', async () => {
    const of = inside()
    await open({ of, page: 'store', store: 'store-main' })
    await host.press('export')
    await host.tick(400)
    of.stored.files['store-main'] = aFile('ready', { bytes: 34 * 1024 ** 2 })
    await host.tick(6000)
    expect(host.prop('export', 'text')).toBe('Download it')
    expect(read(host, 'export-ready')[0]).toBe('34 MiB, ready until')
  })
  it('is opened, by a link that is kept nowhere', async () => {
    await open(at('ready'))
    await host.press('export')
    await host.tick(200)
    expect(host.opened).toEqual([LINK])
    // By the person's own function: what an agent may read gives no link to all of a database.
    expect(sent()).toEqual([['GET', 'store-main/exports/file-1/download', undefined]])
    expect(called(host, 'iii-cloud::api::write')[0]).not.toHaveProperty('idempotency_key')
    expect(paths(host).filter((p) => p.endsWith('/download'))).toEqual([])
  })
  it('says why it failed in its own words, and that it is gone after its hour', async () => {
    await open(at('failed', { reason: { code: 'too_large', message: 'Pay for a bigger plan' } }))
    expect(read(host, 'export-says')).toEqual(['The last one failed. It is over 2 GiB, even packed.'])
    host.dispose()
    await open(at('ready', { expires_at: iso(NOW - MINUTE) }))
    expect(read(host, 'export-says')).toEqual(['The last file is gone: each is kept for one hour.'])
  })
  it('stands at the foot of a phone', async () => {
    await open()
    await host.press('export')
    expect(sent()).toEqual([['POST', 'store-main/exports', undefined]])
  })
  it('of a bucket is said in words: its file can’t come here', async () => {
    await open({ page: 'store', store: 'store-media', stores: [bucket(AT, 40)] })
    expect(there('export')).toBe(false)
    expect(read(host, 'store-notes')[0]).toContain('To export its files, go to iii cloud, among its resources.')
  })
  it('has no button where the worker can’t write', async () => {
    const w = giveInside(worker(world()))
    w.without.add('iii-cloud::api::write')
    await open({ w, page: 'store', store: 'store-main' })
    for (const tag of ['export', 'change:store-main:main', 'copy-now']) expect(there(tag)).toBe(false)
  })
})

describe('the page beside one', () => {
  it('opens from the building, at the one pressed', async () => {
    for (const [env, name] of [
      [{}, 'store'],
      [DESK, 'data'],
    ] as const) {
      if (name === 'data') host.dispose()
      await open({ env, page: 'machines' })
      await host.press('store:store-default')
      await host.tick(400)
      expect(host.deck.at(-1)).toMatchObject({ name, params: { id: 'cour-prod', store: 'store-default' } })
      expect(read(host, 'store-title')).toEqual(['128 MiB of memory'])
    }
  })
  it('says what is wrong once', async () => {
    await open({ env: DESK, stores: [postgres(AT, 17, 20), queue(AT, 128, 0)] })
    await host.press('vault:store-default')
    expect(read(host, 'store-title')).toEqual(['128 wait in it'])
    await host.press('vault:store-main')
    expect(read(host, 'store-title')).toEqual(['Postgres is nearly out of sessions'])
    // How much and how many are one sentence, not two figures side by side.
    host.dispose()
    await open({ env: DESK, stores: [bucket(AT, 40)] })
    expect(read(host, 'store-title')).toEqual(['18 MiB in 40 files'])
    host.dispose()
    await open({ env: DESK, stores: [postgres(AT, 17, 20), queue(AT, 128, 0)] })
    expect(read(host).filter((t) => t.startsWith('128 messages')).length).toBe(1)
  })
})
