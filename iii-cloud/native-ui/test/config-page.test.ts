/** What the workers are told, on screen: versions, a draft, and what is held. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { lasts } from '../src/model/became'
import { lossy } from './changes'
import { app, called, DESK, FOLD, hold, read, TURNED, tagged, worker } from './fake'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { type Json, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard])
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
})
async function open(of: Inside = inside(), env = {}, id = 'cour-prod', w = giveInside(worker(world()), of)) {
  host = await app(w, { env })
  await host.mount('config', { id })
  await host.tick(300)
  return w
}
const drafted = (...set: [string, string, unknown][]): Inside => {
  const of = inside()
  of.config['cour-prod'].draft = set
  return of
}
const there = (tag: string) => tagged(host, tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const sent = () =>
  called(host, 'iii-cloud::api::write').map((p) => [p.method, String(p.path).split('/config')[1], p.body])
const version = async (n: number) => {
  await host.select('version', (host.prop('version', 'options') as string[]).indexOf(String(n)))
  await host.tick(200)
}

describe('a secret inside of a map or a list', () => {
  const words = 'made-up-words-0f9d'
  // Made of two parts, so that nobody takes it for a real one.
  const random = ['k7Qp2mXv', '9RtB2cVn'].join('')
  it.each<[string, unknown]>([
    ['apiKeys', { acme: words }],
    ['auth.signingKeys', { current: words }],
    ['tokens', { ana: words }],
    ['webhooks', { github: words }],
    ['apiKeys.acme', random],
    ['signing_keys.current', random],
    ['cookieKeys', [words]],
    ['authHeader', `Bearer ${words}`],
    ['clients.apiKeys', [{ name: 'acme', value: words }]],
    ['push.last', random],
  ])('isn’t on the page, not even its first letters: %s', async (key, value) => {
    const of = inside()
    of.config['cour-prod'].workers[2].fields.push({ key, from: value, source: 'manifest', applies: 'live' } as never)
    await open(of, DESK)
    await host.press('all-fields')
    await host.tick(200)
    expect(JSON.stringify(host.find('config'))).toContain(key)
    expect(JSON.stringify(host.tree())).not.toMatch(/made-up-w|k7Qp2mXv/)
  })
})

describe('a secret that nobody marked as one', () => {
  it('isn’t on the page, whatever way its name is written', async () => {
    const of = inside()
    const names = ['signingKey', 'encryptionKey', 'accessKey', 'masterKey', 'webhookUrl', 'pwd']
    for (const name of names)
      of.config['cour-prod'].workers[2].fields.push({
        key: `push.${name}`,
        from: 'made-up-words-0f9d',
        source: 'manifest',
        applies: 'live',
      })
    await open(of, DESK)
    await host.press('all-fields')
    await host.tick(300)
    for (const name of names) expect(read(host).join(' ')).toContain(name)
    expect(JSON.stringify(host.tree())).not.toContain('made-up-words-0f9d')
  })
})

describe('the versions', () => {
  it('begin at the one in use, with who applied it and what it changed', async () => {
    await open()
    expect(host.prop('version', 'options')).toEqual(['2', '3', '4', '5', '6', '7', '8', '9', '10'])
    expect(read(host, 'in-view')).toEqual(['Version 9, Ana'])
    expect(read(host, 'is')).toEqual(['in use'])
    expect(read(host, 'changes')).toEqual(['http timeout_ms', '10000 →', '8000 ms'])
    expect(there('foot')).toBe(false)
  })
  it('say which one failed, and offer no way back to it', async () => {
    await open()
    await version(6)
    expect(read(host, 'is')).toEqual(['failed'])
    expect(read(host, 'changes')).toContain('100000')
    expect(there('go-back')).toBe(false)
  })
  it('go back to a good one: what would change, who restarts, and a hold', async () => {
    await open()
    await version(7)
    expect(read(host, 'foot')).toEqual(['2 fields would change', 'app restarts', 'Hold to go back'])
    expect(read(host, 'field:notify near_km')).toEqual(expect.arrayContaining(['2 →', '4 km']))
    await hold(host, 'go-back')
    await host.tick(300)
    expect(sent()).toEqual([['POST', '/versions/7/restore', { expected_version: 9 }]])
    expect(said()).toEqual(['courier production goes back to version 7'])
    expect(read(host, 'foot')).toEqual(['Version 10 is starting', 'app restarts now'])
  })
  it('are read again soon while one is starting', async () => {
    const of = inside()
    of.config['cour-prod'].versions[8].status = 'pending'
    await open(of)
    expect(read(host, 'is')).toEqual(['starting'])
    of.config['cour-prod'].versions[8].status = 'good'
    await host.tick(6000)
    expect(read(host, 'is')).toEqual(['in use'])
  })
})

describe('a change', () => {
  it('is made on a phone where the field was pressed, which may be far under the versions', async () => {
    const w = await open()
    await host.press('field:notify near_km')
    const row = () => host.find('row:notify near_km')
    const inRow = () => JSON.stringify(row()).includes('"testTag":"turn"')
    expect([host.findAll('turn').length, inRow()]).toEqual([1, true])
    // It is the same one while it is changed, and nothing over it goes away.
    const rows = () => host.findAll('fields').flatMap((f) => JSON.stringify(f).match(/"testTag":"field:[^"]*"/g) ?? [])
    const [id, before] = [host.find('turn').id, rows()]
    await host.edit('exact', [], 3)
    await host.tick(3000)
    expect([host.find('turn').id, inRow(), rows()]).toEqual([id, true, before])
    // Nor when something else of its environment is read anew: a look at its workers, its requests.
    Object.assign(w.cloud.projects[0].envs[0], { looping: [], health: 'healthy' })
    await host.emitObserved('iii-cloud::on-change', { kind: 'deploy' })
    await host.tick(2000)
    expect([host.find('turn').id, inRow(), rows()]).toEqual([id, true, before])
    // Pressed again it closes, and is not opened over the list, which would push all of it down.
    await host.press('field:notify near_km')
    expect(host.findAll('turn')).toHaveLength(0)
  })
  /** What stands over the list, whole: where one letter of it is another, its height may be too. */
  const over = (): string => JSON.stringify([host.find('versions'), host.find('changes')]).replace(/"id":\d+,?/g, '')
  const listed = () => tagged(host, 'field:')
  it.each([
    'the version in use',
    'an older one',
    'a draft',
  ])('moves nothing over its row while it is typed: with %s in view', async (name) => {
    const of = name === 'a draft' ? drafted(['http', 'timeout_ms', 9000]) : inside()
    // A row that only the older one has here: it was taken back to its default since.
    const { versions } = of.config['cour-prod']
    versions[6].set.push(['notify', 'note', 'Back soon'])
    versions[7].set.push(['notify', 'note', null])
    of.config['cour-prod'].workers[2].fields.push({
      key: 'note',
      from: '',
      source: 'default',
      applies: 'live',
    } as never)
    await open(of)
    if (name === 'an older one') await version(7)
    const [seen, rows] = [over(), listed()]
    const id = rows[rows.length - 1]
    expect(id).toBe(name === 'an older one' ? 'notify note' : 'notify greeting')
    await host.press(`field:${id}`)
    const row = (): string => JSON.stringify(host.find(`row:${id}`))
    const was = over()
    expect([was === seen, listed(), row().includes('"testTag":"turn"')]).toEqual([name !== 'an older one', rows, true])
    // What is changed and held is the draft, and not the older one that was in view: the head says so with the press.
    if (name === 'an older one')
      expect([read(host, 'in-view'), read(host, 'changes'), host.prop('version', 'selected')]).toEqual([
        ['Version 10, not applied yet'],
        ['Change a value below'],
        (host.prop('version', 'options') as string[]).indexOf('10'),
      ])
    const base = host.prop('exact', 'base')
    // The foot is there before the field has the keyboard: it takes no room from it later.
    const tags = () => JSON.stringify(host.find('foot')).match(/"testTag":"(drop|apply)"/g)
    const foot = tags()
    expect(foot).toHaveLength(2)
    for (const text of ['Here soon', 'Here soon, and Ana brings it to your door before the evening']) {
      await host.edit('exact', [], text)
      await host.tick(3000)
      expect([over() === was, listed(), tags()]).toEqual([true, rows, foot])
      expect([host.prop('exact', 'value'), host.prop('exact', 'base')]).toEqual([[text], base])
      // Its own line stays one line, whatever is typed.
      const own = host.findAll({ type: 'Text' } as never, { within: host.find(`field:${id}`).id })
      expect(own.map((n) => n.props?.maxLines)).toEqual(own.map(() => 1))
    }
    expect(read(host, 'foot')[0]).toBe(name === 'a draft' ? '2 changes' : '1 change')
    // Once it is closed, all of the draft is over the list.
    await host.press(`field:${id}`)
    expect(read(host, 'in-view')).toEqual(['Version 10, not applied yet'])
    expect(read(host, 'changes').join()).toContain('Here soon, and Ana')
  })
  it('leaves what is over the list as it was when another row is pressed', async () => {
    await open()
    const was = over()
    await host.press('field:notify near_km')
    await host.edit('exact', [], 3)
    await host.tick(3000)
    await host.press('field:notify greeting')
    expect([over() === was, host.findAll('turn').length]).toEqual([true, 1])
    expect(JSON.stringify(host.find('row:notify greeting'))).toContain('"testTag":"turn"')
  })
  it('has nothing to drop or to apply before there is one', async () => {
    await open()
    await host.press('field:notify near_km')
    expect(read(host, 'foot').slice(0, 2)).toEqual(['No change yet', 'Change a value, then apply it here'])
    expect([host.prop('drop', 'enabled'), host.prop('apply', 'enabled')]).toEqual([false, false])
  })
  it('has its foot under the list on a phone on its side, where it scrolls with it', async () => {
    await open(undefined, TURNED)
    const order = () => JSON.stringify(host.find('config-body')).match(/"testTag":"(fields|foot)"/g)
    await host.press('field:notify near_km')
    expect(order()).toEqual(['"testTag":"fields"', '"testTag":"foot"'])
  })
  it('stays over the list, where the only one there is opens with the page', async () => {
    await open(drafted(['notify', 'near_km', 4]))
    expect(host.findAll('turn')).toHaveLength(1)
    await host.press('field:notify near_km')
    await version(9)
    await version(10)
    const inRow = () => JSON.stringify(host.find('row:notify near_km')).includes('"testTag":"turn"')
    const top = host.find('turn').id
    await host.edit('exact', [], 6)
    await host.tick(3000)
    expect([host.find('turn').id, inRow()]).toEqual([top, false])
  })
  it('is made beside the list where there is room', async () => {
    await open(undefined, DESK)
    await host.press('field:notify near_km')
    expect(JSON.stringify(host.find('row:notify near_km'))).not.toContain('"testTag":"turn"')
    expect(host.findAll('turn')).toHaveLength(1)
  })
  it('goes into the draft, which nothing reads, and only the hold applies it', async () => {
    await open()
    await host.press('field:notify near_km')
    expect(host.prop('ruler', 'marks')).toEqual([5, 3, 4, 2])
    expect(read(host, 'turn')).toContain('app restarts to read it.')
    await host.slide('ruler', 1)
    await host.tick(300)
    expect(sent()).toEqual([['PATCH', '/draft', { workers: { notify: { near_km: 1 } } }]])
    expect(read(host, 'row:notify near_km')).toEqual(expect.arrayContaining(['2 →', '1 km']))
    expect(read(host, 'foot')).toEqual(expect.arrayContaining(['1 change', 'app restarts']))
    await hold(host, 'apply', 200)
    expect(sent()).toHaveLength(1)
    await hold(host, 'apply')
    await host.tick(300)
    expect(sent()[1]).toEqual(['POST', '/apply', { expected_version: 9 }])
    expect(said()).toEqual(['courier production takes the changes'])
  })
  it('sends nothing when somebody added to the draft meanwhile', async () => {
    const of = drafted(['notify', 'near_km', 1])
    await open(of)
    of.config['cour-prod'].draft.push(['http', 'timeout_ms', 1])
    await hold(host, 'apply')
    await host.tick(300)
    expect(sent()).toEqual([])
    expect(said()).toEqual(['Somebody changed it meanwhile. Nothing was sent.'])
    // And now both are on the screen.
    expect(read(host, 'foot')[0]).toBe('2 changes')
  })
  it('that stands alone may be turned at once; of two, the one that is tapped', async () => {
    await open(drafted(['notify', 'near_km', 1]))
    expect(host.prop('ruler', 'value')).toBe(1)
    host.dispose()
    await open(drafted(['notify', 'near_km', 1], ['http', 'timeout_ms', 1000]))
    expect(host.findAll('ruler')).toEqual([])
    await host.press('field:http timeout_ms')
    expect(host.prop('ruler', 'value')).toBe(1000)
  })
  it('is dropped, back to what is in use', async () => {
    await open(drafted(['notify', 'near_km', 1], ['notify', 'quiet', true]))
    await host.press('drop')
    await host.tick(300)
    // There were more versions than the page reads: the switch may have been set in an old one.
    expect(sent()).toEqual([['PATCH', '/draft', { workers: { notify: { near_km: 2, quiet: false } } }]])
    expect(read(host, 'in-view')).toEqual(['Version 9, Ana'])
  })
  it('is dropped, and what nobody set before it isn’t set by that', async () => {
    const of = drafted(['notify', 'near_km', 1], ['notify', 'quiet', true])
    of.config['cour-prod'].versions.splice(0, 2)
    await open(of)
    await host.press('drop')
    await host.tick(300)
    expect(sent()).toEqual([['PATCH', '/draft', { workers: { notify: { near_km: 2, quiet: null } } }]])
    expect([read(host, 'in-view'), of.config['cour-prod'].draft]).toEqual([['Version 9, Ana'], []])
  })
  it('back to a default is dropped as well', async () => {
    const of = inside()
    await open(of)
    await host.press('field:notify near_km')
    await host.press('default')
    await host.tick(300)
    expect(read(host, 'row:notify near_km')).toEqual(expect.arrayContaining(['2 →', '5 km']))
    expect(there('default')).toBe(false)
    await host.press('drop')
    await host.tick(300)
    expect(sent()[1][2]).toEqual({ workers: { notify: { near_km: 2 } } })
    expect([of.config['cour-prod'].draft, read(host, 'foot')[0]]).toEqual([[], 'No change yet'])
  })
  it.each(['default', 'drop'])('that is done although no answer came is not said to have failed: %s', async (tag) => {
    const of = drafted(['notify', 'near_km', 1])
    const w = giveInside(worker(world()), of)
    const did = lossy(w, 'connection_lost', true, 2)
    await open(of, {}, 'cour-prod', w)
    await host.press(tag)
    await host.tick(lasts() + 60_000)
    expect(did).toHaveLength(1)
    expect(said().join(' ')).not.toMatch(/isn’t|Nothing|didn’t/)
  })
  it('that iii cloud doesn’t let go is still there, and that is said', async () => {
    const w = giveInside(worker(world()), drafted(['notify', 'near_km', 1]))
    await open(inside(), {}, 'cour-prod', w)
    w.more['iii-cloud::api::write'] = () => ({ status: 422, body: { error: { code: 'INVALID', message: 'No.' } } })
    await host.press('drop')
    await host.tick(300)
    expect(said()).toEqual(['Nothing was dropped: No'])
  })
  it('takes a value it had, and its default', async () => {
    await open()
    await host.press('field:notify near_km')
    expect(tagged(host, 'had:')).toEqual(['2', '7'])
    await host.press('had:2')
    await host.tick(300)
    await host.press('default')
    await host.tick(300)
    expect(sent().map((s) => s[2])).toEqual([
      { workers: { notify: { near_km: 3 } } },
      { workers: { notify: { near_km: null } } },
    ])
    expect(read(host, 'row:notify near_km')).toEqual(expect.arrayContaining(['2 →', '5 km']))
  })
  it('of a word or a switch is written as what it is', async () => {
    await open()
    await host.press('all-fields')
    await host.press('field:notify quiet')
    expect(there('ruler')).toBe(false)
    await host.edit('exact', [], true)
    await host.tick(300)
    expect(sent()[0][2]).toEqual({ workers: { notify: { quiet: true } } })
  })
  it('that iii cloud refuses leaves the draft as it was, and says why', async () => {
    const w = giveInside(worker(world()), inside())
    w.more['iii-cloud::api::write'] = () => ({
      status: 422,
      body: { error: { code: 'INVALID', message: 'workers.notify.near_km must be above 0.' } },
    })
    await open(inside(), {}, 'cour-prod', w)
    await host.press('field:notify near_km')
    await host.slide('ruler', 0)
    await host.tick(300)
    const why = 'What you typed in notify near_km isn’t saved: workers.notify.near_km must be above 0.'
    expect([read(host, 'typed'), said(), host.prop('apply', 'enabled')]).toEqual([[why], [], false])
  })
})

describe('a change that isn’t shown', () => {
  const words = 'made-up-words-0f9d'
  const locked = (...more: [string, string, unknown][]) => {
    const of = drafted(...more)
    of.config['cour-prod'].workers[2].fields.push(
      { key: 'db.host', from: `db-${'7f3k'}9x2m.internal`, source: 'manifest', applies: 'restart:app' },
      { key: 'db.password2', from: words, source: 'manifest', applies: 'restart:app' },
      { key: 'maps.token', from: words, source: 'manifest', applies: 'restart:app' },
    )
    return of
  }
  const WHY = 'It may be a secret, so it isn’t shown. Change it where it is set.'
  it('is told beside the hold, by name, and the host of a database is shown', async () => {
    await open(locked(['notify', 'db.host', 'db-1a2b3c4d.elsewhere'], ['notify', 'db.password2', `${words}-2`]))
    expect(read(host, 'foot')).toEqual(
      expect.arrayContaining(['2 changes', 'app restarts', '1 of them isn’t shown here: notify db.password2.']),
    )
    expect(read(host, 'changes')).toEqual([
      ...['notify db.host', `db-${'7f3k'}9x2m.internal →`, 'db-1a2b3c4d.elsewhere'],
      ...['notify db.password2', 'changed, not shown'],
    ])
    expect(JSON.stringify(host.tree())).not.toContain(words)
  })
  it('is told of several, and of the only one', async () => {
    await open(locked(['notify', 'db.password2', `${words}-2`], ['notify', 'maps.token', `${words}-2`]))
    expect(read(host, 'foot')).toContain('2 of them aren’t shown here: notify db.password2 and notify maps.token.')
    host.dispose()
    await open(locked(['notify', 'maps.token', `${words}-2`]))
    expect(read(host, 'foot')).toContain('It isn’t shown here: notify maps.token.')
    host.dispose()
    await open(drafted(['notify', 'near_km', 1]))
    expect(read(host, 'foot').join(' ')).not.toContain('shown')
  })
  it('is told of a version to go back to as well', async () => {
    const of = locked()
    of.config['cour-prod'].versions[7].set.push(['notify', 'maps.token', `${words}-2`])
    await open(of)
    await version(7)
    expect(read(host, 'foot')).toEqual(
      expect.arrayContaining(['3 fields would change', '1 of them isn’t shown here: notify maps.token.']),
    )
  })
  it('stays when the others are dropped, and is named before and after', async () => {
    const of = drafted(['notify', 'push.api_key', `${words}-2`], ['notify', 'near_km', 1])
    await open(of)
    const stays = 'notify push.api_key can’t be dropped from here.'
    expect(read(host, 'foot')).toEqual(
      expect.arrayContaining(['2 changes', '1 of them isn’t shown here: notify push.api_key.', stays]),
    )
    await host.press('drop')
    await host.tick(300)
    expect(sent()).toEqual([['PATCH', '/draft', { workers: { notify: { near_km: 2 } } }]])
    // Whoever holds now is told what else would be applied, and there is nothing left to drop.
    expect(read(host, 'foot')).toEqual(
      expect.arrayContaining(['1 change', 'It isn’t shown here: notify push.api_key.', stays, 'Hold to apply']),
    )
    expect(there('drop')).toBe(false)
    expect(JSON.stringify([host.tree(), sent()])).not.toContain(words)
  })
  it('is dropped where nothing has to be sent for it: nobody had set it', async () => {
    const of = drafted(['notify', 'push.api_key', `${words}-2`], ['notify', 'maps.token', `${words}-2`])
    of.config['cour-prod'].versions.splice(0, 2)
    of.config['cour-prod'].workers[2].fields.push({ key: 'maps.token', from: null, source: 'default', applies: 'live' })
    await open(of)
    expect(read(host, 'foot').join(' ')).not.toContain('dropped')
    await host.press('drop')
    await host.tick(300)
    expect(sent()[0][2]).toEqual({ workers: { notify: { 'push.api_key': null, 'maps.token': null } } })
    expect(of.config['cour-prod'].draft).toEqual([])
  })
  it('stays as well when the versions couldn’t all be read', async () => {
    const of = drafted(['notify', 'push.api_key', `${words}-2`])
    of.config['cour-prod'].versions.splice(0, 2)
    const w = giveInside(worker(world()), of)
    w.cloud.refused['/versions/5/diff'] = { status: 500, code: 'INTERNAL', message: 'x' }
    await open(of, {}, 'cour-prod', w)
    expect([there('drop'), read(host, 'foot')]).toEqual([
      false,
      expect.arrayContaining(['notify push.api_key can’t be dropped from here.']),
    ])
  })
  it('has its reason and the way on its row, and only there', async () => {
    for (const env of [{}, DESK]) {
      await open(locked(), env)
      await host.press('all-fields')
      await host.tick(200)
      for (const f of ['db.password2', 'maps.token', 'push.api_key'])
        expect(read(host, `row:notify ${f}`)).toEqual(expect.arrayContaining(['not shown', WHY]))
      expect(read(host, 'row:notify db.host')).not.toContain(WHY)
      expect(read(host, 'fields').filter((t) => t === WHY)).toHaveLength(3)
      host.dispose()
    }
    await open()
  })
})

describe('the fields', () => {
  it('are the ones somebody set, and all of them when asked', async () => {
    await open()
    expect(tagged(host, 'field:')).toEqual([
      'http timeout_ms',
      'http cors.max_age_s',
      'api eta.refresh_s',
      'api page_size',
      'notify near_km',
      'notify greeting',
    ])
    expect(read(host, 'field:notify near_km')).toEqual(expect.arrayContaining(['Leo, version 8', '2 km']))
    await host.press('all-fields')
    expect(read(host, 'field:http port')).toContain('set by iii cloud')
    expect(read(host, 'field:http cors.allowed_origins')).toContain('set in worker-compose.yaml')
    expect(read(host, 'field:notify push.api_key')).toContain('not shown')
    expect(read(host, 'field:notify quiet')).toContain('default')
  })
  it('are all there while nobody set one', async () => {
    const of = inside()
    of.config['cour-prod'].versions = []
    await open(of)
    expect(tagged(host, 'field:').length).toBe(10)
    expect(there('all-fields')).toBe(false)
    expect(read(host, 'in-view')).toEqual(['Version 1 starts with your first change'])
    expect(host.findAll('version')).toEqual([])
  })
  it('stand beside the versions on a fold and a desk', async () => {
    for (const env of [FOLD, DESK]) {
      await open(inside(), env)
      expect(there('config-body')).toBe(false)
      expect(there('fields')).toBe(true)
      host.dispose()
    }
    await open()
    expect(there('config-body')).toBe(true)
  })
  it('say so where no worker takes any', async () => {
    await open(inside(), {}, 'shop-prod')
    expect(read(host, 'no-config')).toContain('Nothing to tell them')
  })
})

describe('who may', () => {
  const as = (role: string): Json =>
    status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role }] } })
  it.each([
    ['owner', true],
    ['developer', false],
  ])('%s in production', async (role, may) => {
    const w = giveInside(worker(world(), { status: as(role) }), drafted(['notify', 'near_km', 1]))
    await open(inside(), {}, 'cour-prod', w)
    expect([there('apply'), there('drop'), there('cant-change')]).toEqual([may, may, !may])
    if (may) await host.press('field:notify near_km')
    else await expect(host.press('field:notify near_km')).rejects.toThrow('not subscribed')
    expect(there('turn')).toBe(may)
  })
  it('outside production a developer applies with a tap', async () => {
    const of = drafted(['notify', 'near_km', 1])
    of.config['cour-stg'] = of.config['cour-prod']
    await open(of, {}, 'cour-stg', giveInside(worker(world(), { status: as('developer') }), of))
    await host.press('apply')
    await host.tick(300)
    expect(sent()[0]).toEqual(['POST', '/apply', { expected_version: 9 }])
  })
})

describe('the row of a field', () => {
  const row = (tag: string) => read(host, tag).filter((x) => !/version|not saved/.test(x))
  it('has room for its name beside a long text: what it was is over the list', async () => {
    await open(drafted(['notify', 'greeting', 'Almost there soon, Ana four'], ['notify', 'near_km', 30]))
    expect(read(host, 'changes')).toContain('Almost there →')
    const [name, ...rest] = row('field:notify greeting')
    expect([name, ...rest]).toEqual(['greeting', 'Almost there soon, Ana f…'])
    expect(row('field:notify near_km')).toEqual(['near_km', '2 →', '30 km'])
  })
})

describe('where a language is read from right to left', () => {
  it('has the arrow pointing at what it becomes', async () => {
    const order = async (env: Json) => {
      host = await app(giveInside(worker(world()), inside()), { env })
      await host.mount('config', { id: 'cour-prod' })
      await host.tick(300)
      await host.press('field:tracker eta.refresh_s').catch(() => undefined)
      await host.select('version', 1)
      await host.tick(200)
      const [was, is] = read(host, 'changes').slice(1, 3)
      return [was.endsWith('→'), is.endsWith('→')]
    }
    expect(await order({})).toEqual([true, false])
    host.dispose()
    expect(await order({ platform: 'android', locale: 'ar-EG' })).toEqual([false, true])
  })
})
