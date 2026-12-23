/** How an environment is set, on screen: the sentences and their words, what waits for a deploy, and the addresses. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, read, tagged, type Worker, worker } from './fake'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { domain, environment } from './settings'
import { type Json, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard]).replaceAll('"$item"', '')
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
  expect(all).not.toMatch(/[$€£]|\b(plan|bill\w*|paid|tier|price|upgrade)\b/i)
})
interface Opening {
  of?: Inside
  env?: Json
  id?: string
  role?: string
  w?: Worker
  page?: string
}
async function open({ of = inside(), env = {}, id = 'cour-prod', role, w, page = 'settings' }: Opening = {}) {
  const as = { connection: { ...(status().connection as Json), teams: [{ ...TEAM, role }] } }
  const by = w ?? giveInside(worker(world(), role ? { status: status(as) } : {}), of)
  host = await app(by, { env })
  await host.mount(page, { id })
  await host.tick(400)
  return by
}
const there = (tag: string) => host.findAll(tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const sent = () =>
  called(host, 'iii-cloud::api::write').map((p) => [p.method, String(p.path).split('/environments/')[1], p.body])
/** The words that change in both sentences, by their ids. */
const words = () =>
  [0, 1].flatMap((i) =>
    (host.prop(`sentence:${i}`, 'parts') as (string | Json)[]).flatMap((p) => (typeof p === 'string' ? [] : [p])),
  )
const word = (id: string) => words().find((w) => w.id === id)?.text
const choose = (id: string) => host.select(`sentence:${['access', 'power', 'name'].includes(id) ? 1 : 0}`, id as never)

describe('the sentences', () => {
  it('say how it is set, and a word is changed in its place', async () => {
    await open()
    expect(host.prop('tabs', 'options')).toContain('Settings')
    expect(words().map((w) => w.id)).toEqual([
      'trigger',
      'branch',
      'manifest',
      'build',
      'worker',
      'release',
      'path',
      'timeout',
      'access',
      'power',
      'name',
    ])
    await choose('timeout')
    expect(host.prop('word', 'value')).toBe('30s')
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.type('word', '15')
    await host.press('save')
    await host.tick(400)
    expect(sent()).toEqual([
      ['PATCH', 'cour-prod', { settings: { healthcheck: { path: '/healthz', timeout: '15s' } } }],
    ])
    expect(said()).toEqual(['Saved. It counts from the next deploy on.'])
    expect(word('timeout')).toBe('15 s')
    expect(there('editor:timeout')).toBe(false)
  })
  it('don’t take what iii cloud would refuse, and say why', async () => {
    await open()
    await choose('path')
    await host.type('word', 'healthz')
    expect(read(host, 'hint')).toEqual(['It starts with / and has no space.'])
    expect(host.prop('save', 'enabled')).toBe(false)
  })
  it('send nothing when somebody changed the same word meanwhile', async () => {
    const of = inside()
    await open({ of })
    await choose('build')
    await host.type('word', 'pnpm build:all')
    of.set.settings['cour-prod'] = { settings: { ...(environment().settings as Json), build_command: 'make' } }
    await host.press('save')
    await host.tick(200)
    expect(sent()).toEqual([])
    expect(said()).toEqual(['Somebody changed it meanwhile. Nothing was sent.'])
  })
  it('take back what isn’t wanted any more', async () => {
    await open()
    await choose('release')
    await host.type('word', '')
    await host.press('save')
    await host.tick(400)
    expect(sent()[0][2]).toEqual({ settings: { release: null } })
    expect([word('release'), word('worker')]).toEqual(['Nothing', undefined])
    // Who ran it and for how long at most come back with it.
    expect(read(host, 'was')).toEqual(['It was pnpm migrate.', 'Put it back'])
    await host.press('put-back')
    await host.tick(400)
    expect(sent()[1][2]).toEqual({ settings: { release: { worker: 'api', command: 'pnpm migrate', timeout: '5m' } } })
    expect([word('release'), there('was')]).toEqual(['pnpm migrate', false])
  })
  it('offer who can open it only where iii cloud keeps that', async () => {
    const of = inside()
    await open({ of })
    await choose('access')
    await host.select('pick', 1)
    await host.press('save')
    await host.tick(400)
    expect(sent()[0][2]).toEqual({ settings: { web: { serve: 'container', port: 3000, access: 'team' } } })
    host.dispose()
    of.set.settings['cour-prod'] = { settings: { web: null } }
    await open({ of })
    expect(word('access')).toBe(undefined)
  })
  it('say it when the compose file sets a word too', async () => {
    const of = inside()
    of.set.settings['cour-prod'] = { from_file: ['build'] }
    await open({ of })
    await choose('build')
    expect(host.prop('in-file', 'visible')).not.toBe(false)
    await choose('branch')
    expect(host.prop('in-file', 'visible')).toBe(false)
  })
  it('are only read where the person can’t change them, or the worker can’t write', async () => {
    await open({ role: 'developer' })
    await choose('build')
    expect(there('editor:build')).toBe(false)
    expect(read(host, 'who-may')[0]).toBe(
      'Only owners and admins of the team deploy it and change this. Ask one of them.',
    )
    host.dispose()
    const w = giveInside(worker(world()))
    w.without.add('iii-cloud::api::write')
    await open({ w, page: 'domains' })
    expect(there('add')).toBe(false)
  })
  it('can’t be read, and say so', async () => {
    const w = giveInside(worker(world()))
    w.cloud.refused['/cour-prod'] = { status: 503, code: 'DOWN', message: 'x' }
    await open({ w })
    expect(read(host, 'settings-failed')[0]).toBe('Couldn’t read how it is set')
  })
})

describe('what waits for a deploy', () => {
  const waiting = () => {
    const of = inside()
    of.set.settings['cour-prod'] = { pending: ['healthcheck', 'groups'] }
    return of
  }
  it('is said, and nothing is there when nothing waits', async () => {
    await open()
    expect(there('foot')).toBe(false)
    host.dispose()
    await open({ of: waiting() })
    expect(read(host, 'waiting')).toEqual(['2 changes, saved: when it is live and its machines'])
    expect(read(host, 'waiting-does')[0]).toMatch(/^From the next deploy on, not before\. Deployed now, it is #57’s/)
  })
  it('is deployed by a hold, with the commit that serves', async () => {
    await open({ of: waiting() })
    await host.press('deploy')
    expect(sent()).toEqual([])
    await hold(host, 'deploy')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'cour-prod/deployments', { commit: expect.stringMatching(/^[0-9a-f]{7,40}$/) }]])
    expect(said().at(-1)).toMatch(/^courier production gets #57’s commit again/)
    expect(there('deploy')).toBe(false)
  })
  it('isn’t deployed over a newer version that came meanwhile', async () => {
    const w = await open({ of: waiting() })
    const all = w.cloud.deployments['cour-prod']
    all.unshift({ ...all[0], id: 'dep-new', number: 58, status: 'in_progress', current: false })
    await hold(host, 'deploy')
    await host.tick(200)
    expect(sent()).toEqual([])
    expect(said().at(-1)).toBe('#58 is newer than #57. Nothing was sent.')
  })
  it('waits for the one on its way', async () => {
    const of = inside()
    of.set.settings['shop-prod'] = { pending: ['branch'] }
    await open({ of, id: 'shop-prod' })
    expect(read(host, 'waiting-does')).toEqual(['They count from the deploy after #214 on.'])
    expect(there('deploy')).toBe(false)
  })
})

describe('the last word', () => {
  it('stops production by a hold, and says what that does', async () => {
    await open()
    await choose('power')
    expect(read(host, 'power-does')[0]).toMatch(/^Stopped, nobody can open it/)
    await host.press('power')
    expect(sent()).toEqual([])
    await hold(host, 'power')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'cour-prod/machines/stop', undefined]])
    expect(word('power')).toBe('stopped')
  })
  it('starts what is stopped', async () => {
    await open({ id: 'cour-stg' })
    expect(word('power')).toBe('stopped')
    await choose('power')
    await host.press('power')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'cour-stg/machines/start', undefined]])
  })
})

describe('its addresses', () => {
  const two = () => {
    const of = inside()
    of.set.domains['cour-prod'] = [domain('acme.example', 'active'), domain('go.acme.example', 'pending_dns')]
    return of
  }
  it('are on a page of their own on a phone, and beside the sentences where there is room', async () => {
    await open()
    await host.press('to:domains')
    expect(host.deck.at(-1)).toMatchObject({ name: 'domains', params: { id: 'cour-prod' } })
    for (const env of [FOLD, DESK]) {
      host.dispose()
      await open({ env, of: two() })
      expect([there('addresses'), there('as-code')]).toEqual([true, true])
      await host.press('copy-block')
      expect(host.clipboard.at(-1)).toMatch(/^cloud:\n/)
    }
  })
  it('say which open, and what the others lack, to be copied or sent', async () => {
    await open({ of: two(), page: 'domains' })
    expect(tagged(host, 'domain:')).toEqual(['acme.example', 'go.acme.example'])
    expect(read(host, 'domain-title')).toEqual(['Its records aren’t there yet'])
    expect(tagged(host, 'record:')).toEqual(['TXT', 'CNAME'])
    await host.press('copy:TXT:value')
    await host.press('copy:CNAME:value')
    expect(host.clipboard).toEqual(['iii-verify=7f3a9c1e', 'courier.acme.example'])
    await host.press('send:go.acme.example')
    expect(JSON.stringify(host.shared)).toContain('_iii-cloud.go.acme.example')
  })
  it('are looked at again now', async () => {
    await open({ of: two(), page: 'domains' })
    await host.press('check:go.acme.example')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'cour-prod/domains/dom-go.acme.example/check', undefined]])
    expect(said()).toEqual(['go.acme.example: its certificate is being made'])
    expect(tagged(host, 'record:')).toEqual([])
  })
  it('take another one, as it was pasted', async () => {
    await open({ page: 'domains' })
    await host.press('add')
    await host.type('host', 'shop')
    expect(host.prop('add-it', 'enabled')).toBe(false)
    await host.type('host', 'https://Shop.example/')
    await host.press('add-it')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'cour-prod/domains', { hostname: 'shop.example' }]])
    expect(tagged(host, 'domain:')).toEqual(['shop.example'])
    expect(there('adding')).toBe(false)
  })
  it('send to an owner when the team has no room for more, and say nothing of why', async () => {
    const w = giveInside(worker(world()))
    w.cloud.refused['/domains'] = { status: 409, code: 'PLAN_LIMIT_REACHED', message: 'Your plan holds 3. Upgrade.' }
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) =>
      String(p.path).endsWith('/domains') ? { status: 200, body: { domains: [] } } : api(p, h)
    await open({ w, page: 'domains' })
    await host.press('add')
    await host.type('host', 'shop.example')
    await host.press('add-it')
    await host.tick(200)
    expect(said()).toEqual(['shop.example wasn’t added: Ask an owner of the team'])
  })
})

describe('taking an address away', () => {
  const two = () => {
    const of = inside()
    of.set.domains['cour-prod'] = [domain('acme.example', 'active'), domain('go.acme.example', 'pending_dns')]
    of.set.domains['cour-stg'] = [domain('try.acme.example', 'active')]
    return of
  }
  const within = (host_: string, tag: string) => host.findAll(tag, { within: host.find(`domain:${host_}`).id })
  it('says when it stops, is held in production, and leaves the list by being read again', async () => {
    await open({ of: two(), page: 'domains' })
    await host.press(within('acme.example', 'away')[0].id)
    expect(read(host, 'away-says')).toEqual([
      'It leaves this list at once, and within a minute it brings nobody here any more. courier.acme.example goes on ' +
        'working. Its records stay where its DNS is kept: take them out there too. To have it back, it is added and checked again.',
    ])
    await host.press('away-yes')
    expect(sent()).toEqual([])
    await hold(host, 'away-yes')
    await host.tick(300)
    expect(sent()).toEqual([['DELETE', 'cour-prod/domains/dom-acme.example', undefined]])
    expect(said().at(-1)).toBe('courier production has no acme.example any more')
    expect(tagged(host, 'domain:')).toEqual(['go.acme.example'])
  })
  it('is a second tap elsewhere, and nothing when it isn’t as it was', async () => {
    const of = two()
    await open({ of, page: 'domains', id: 'cour-stg' })
    await host.press('away')
    of.set.domains['cour-stg'][0].status = 'failed'
    await host.press('away-yes')
    await host.tick(300)
    expect(sent()).toEqual([])
    expect(said()).toEqual(['Somebody changed try.acme.example meanwhile. Nothing was sent.'])
    expect(read(host, 'away-says').join()).toContain('It isn’t open yet')
    await host.press('away-yes')
    await host.tick(300)
    expect(tagged(host, 'domain:')).toEqual([])
  })
  it('isn’t there where the person can’t', async () => {
    await open({ of: two(), page: 'domains', role: 'developer' })
    expect([tagged(host, 'domain:').length, there('away')]).toEqual([2, false])
  })
})

describe('a version that waits for a value', () => {
  async function waits(w = giveInside(worker(world()))) {
    host = await app(w)
    await host.mount('deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
    await host.tick(400)
  }
  it('says what it brings', async () => {
    await waits()
    const steps = host.prop('brings-steps', 'items') as Json[]
    expect(steps.map((s) => s.title)).toEqual([
      'The bucket voice is made',
      'pnpm migrate runs first',
      'inbox and replies change',
      'It serves support-production.acme.example',
    ])
  })
  it('says it when the same code serves on staging already', async () => {
    const w = giveInside(worker(world()))
    const now = w.cloud.deployments['supp-stg'].find((d) => d.current) as { commit: Json }
    now.commit = { ...now.commit, sha: 'd07b9e4' }
    await waits(w)
    expect((host.prop('brings-steps', 'items') as Json[])[0]).toMatchObject({
      title: 'staging has it already',
      state: 'done',
    })
  })
  it('takes the value another environment has, by a hold, unseen', async () => {
    await waits()
    const copy = 'copy:CHAT_WEBHOOK_SECRET'
    expect(there(copy)).toBe(true)
    await hold(host, copy)
    await host.tick(300)
    expect(called(host, 'iii-cloud::values::save')).toEqual([
      {
        environment_id: 'supp-prod',
        items: [{ from: 'copy', name: 'CHAT_WEBHOOK_SECRET', environment_id: 'supp-stg' }],
      },
    ])
    expect(there(copy)).toBe(false)
    expect(there('has:CHAT_WEBHOOK_SECRET')).toBe(true)
    expect(there('send:dep-supp-prod-88')).toBe(true)
  })
  it('goes on when what it brings can’t be read', async () => {
    const w = giveInside(worker(world()))
    w.cloud.refused['/plan'] = { status: 503, code: 'DOWN', message: 'x' }
    await waits(w)
    expect(host.prop('brings-unread', 'visible')).not.toBe(false)
    expect((host.prop('brings-steps', 'items') as Json[]).length).toBe(1)
  })
})
