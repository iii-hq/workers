/** The values of a project on screen: what each environment has, one opened, and a secret that goes in and never comes out. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, paths, read, tagged, worker } from './fake'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { valuesOf } from './values'
import { at, iso, type Json, NOW, world } from './world'

let host: TestHost
const insideWorker = (of: Inside = inside()) => giveInside(worker(world()), of)
afterEach(() => {
  const { exceptions, violations } = host
  // Whatever a test did, what is kept is never on this side.
  const all = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard, [...host.storage.values()]])
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
})
async function open(of: Inside = inside(), id = 'shop-prod', env = {}, w = insideWorker(of)) {
  host = await app(w, { env })
  await host.mount('values', { id })
  await host.tick(300)
  // On a phone what is missing is one press away: its page would stand over the wall.
  if (there('missing-one')) await host.press('missing-one')
  return w
}
const SAVE = 'iii-cloud::values::save'
const NAME = 'GIFT_CARD_SIGNING_KEY'
const VALUE = 'sk_made-up-0f9d'
const there = (tag: string) => tagged(host, tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const heard = (tag: string) => host.prop(tag, 'a11yLabel')
const pick = async (name: string, env: string) => {
  await host.press(`plate:${name}:${env}`)
  await host.tick(50)
}
/** Everything the app said to the host but the calls that carry a value. */
const elsewhere = (value: string): boolean =>
  JSON.stringify([
    host.requests.filter(
      (r) => r.method !== 'call' || ![SAVE, 'iii-cloud::secret::generate'].includes(String(r.args.fn)),
    ),
    host.toasts,
    host.logs,
    host.errors,
    host.clipboard,
    [...host.storage.values()],
    host.tree(),
  ]).includes(value)

describe('the wall', () => {
  it('begins with what is missing, one press away on a phone, and where it could come from', async () => {
    host = await app(insideWorker())
    await host.mount('values', { id: 'shop-prod' })
    await host.tick(300)
    expect([there('worth'), !!host.prop('values-panes', 'showDetail')]).toEqual([false, false])
    await host.press('missing-one')
    // A page of its own: its bar says whose it is, and Back leaves it before it leaves the environment.
    expect(host.prop('values-panes', 'showDetail')).toBe(true)
    expect([host.find('worth').type, host.prop('worth', 'title'), host.prop('worth', 'subtitle')]).toEqual([
      'Page',
      'A secret',
      'shop',
    ])
    expect(read(host, 'worth-name')).toEqual([NAME])
    await host.emit('values-panes', 'dismiss')
    expect([there('worth'), !!host.prop('values-panes', 'showDetail')]).toEqual([false, false])
    host.dispose()
    await open(inside(), 'shop-prod', FOLD)
    expect(read(host, 'wall-title')).toEqual(['Production is missing one secret'])
    expect(tagged(host, 'value:')[0]).toBe(NAME)
    expect(read(host, 'worth-name')).toEqual([NAME])
    expect(read(host, 'worth-says')).toEqual(['api and mailer can’t start without it: the next deploy waits for it.'])
    expect(host.prop('copy-from', 'text')).toBe('Copy staging’s')
  })
  it('is one plate where environments have the same, and one each for secrets', async () => {
    await open()
    expect(tagged(host, 'plate:HTTP_TIMEOUT_MS:')).toEqual(['shop-prod', 'shop-stg'])
    expect(heard('plate:HTTP_TIMEOUT_MS:shop-stg')).toBe('HTTP_TIMEOUT_MS on staging and dev: 10000')
    expect(tagged(host, 'plate:SENDER:')).toEqual(['shop-prod'])
    expect(tagged(host, 'plate:WAREHOUSE_KEY:')).toEqual(['shop-prod', 'shop-stg', 'shop-dev'])
    expect(heard('plate:WAREHOUSE_KEY:shop-dev')).toBe('WAREHOUSE_KEY on dev: set')
    expect(heard('plate:LOG_LEVEL:shop-prod')).toBe('LOG_LEVEL on production: info default')
  })
  it('says who set a secret, where there is room for it', async () => {
    await open()
    expect(read(host, `plate:${NAME}:shop-stg`)).not.toContain('Mira,')
    host.dispose()
    await open(inside(), 'shop-prod', FOLD)
    expect(read(host, `plate:${NAME}:shop-stg`)).toContain('Mira,')
  })
  it('says which version waits, and since when', async () => {
    await open(inside(), 'supp-prod')
    expect(read(host, 'plate:CHAT_WEBHOOK_SECRET:supp-prod')).toEqual(['#88 waits'])
    expect(read(host, 'values-body')).toContain('#88 waits for it since')
    expect(read(host, 'worth-says')).toEqual(['api reads it, and #88 waits until production has one.'])
  })
  it('opens nothing by itself on a phone when nothing is missing', async () => {
    await open(inside(), 'shop-stg')
    expect(read(host, 'wall-title')).toEqual(['Nothing is missing on staging'])
    expect(there('worth')).toBe(false)
    await pick('SENDER', 'shop-prod')
    expect(there('worth')).toBe(true)
    await host.emit('values-panes', 'dismiss')
    expect(there('worth')).toBe(false)
  })
  it('says so when the code asks for no value, and when nothing could be read', async () => {
    await open(inside(), 'docs-prod')
    expect(read(host, 'no-values')).toContain('It asks for no values')
    host.dispose()
    const w = insideWorker()
    w.more['iii-cloud::values'] = () => {
      throw new HostError('CLOUD_UNREACHABLE', 'no')
    }
    await open(inside(), 'shop-prod', {}, w)
    expect(read(host, 'values-failed').join(' ')).toContain('iii cloud can’t be reached')
  })
  it('puts what isn’t in use yet first, also when that is only known later', async () => {
    const of = inside()
    of.values['shop-prod'][NAME] = { type: 'secret', value: SECRET, at: at(-9), by: 'Leo' }
    of.values['shop-prod'].HTTP_TIMEOUT_MS = { type: 'variable', value: '5000', at: at(0, 15, 11), by: 'Ana' }
    const w = insideWorker(of)
    const api = w.more['iii-cloud::api']
    let answer = () => {}
    const later = new Promise<void>((done) => {
      answer = done
    })
    w.more['iii-cloud::api'] = async (p, h) => {
      if (String(p.path).endsWith('/variables')) await later
      return api(p, h)
    }
    await open(of, 'shop-prod', FOLD, w)
    // Who reads each is waited for, half a second: nothing is said to be missing, or not asked for, meanwhile.
    expect([there('values-reading'), there('no-values'), there('wall')]).toEqual([true, false, false])
    await host.tick(300)
    expect(tagged(host, 'value:').slice(0, 2)).toEqual([NAME, 'HTTP_TIMEOUT_MS'])
    answer()
    await host.tick(300)
    expect(tagged(host, 'value:').slice(0, 3)).toEqual(['HTTP_TIMEOUT_MS', NAME, 'WAREHOUSE_URL'])
    expect(read(host, 'how')).toContain('Ana changed it')
  })
  it('draws seventy names a few at a time, and all of them', async () => {
    for (const env of [{}, DESK]) {
      const w = insideWorker()
      const many = (all: Json[]) =>
        Array.from({ length: 12 }, (_, i) => all.map((x) => (i ? { ...x, name: `${x.name}_${i}` } : x))).flat()
      const [values, api] = [w.more['iii-cloud::values'], w.more['iii-cloud::api']]
      w.more['iii-cloud::values'] = (p, h) => {
        const said = values(p, h) as Json
        return { ...said, items: many(said.items as Json[]) }
      }
      w.more['iii-cloud::api'] = (p, h) => {
        const said = api(p, h) as { body: Json }
        const all = said.body?.variables as Json[] | undefined
        return all ? { ...said, body: { ...said.body, variables: many(all) } } : said
      }
      host = await app(w, { env })
      await host.mount('values', { id: 'shop-prod' })
      await host.tick(1000)
      expect(tagged(host, 'value:')).toHaveLength(72)
      // Each answer to the host has only a few of them: none is a long wait.
      const drawn = host.messages.map((m) => JSON.stringify(m).match(/value:/g)?.length ?? 0)
      expect(drawn.reduce((a, n) => a + n, 0)).toBe(72)
      expect(Math.max(...drawn)).toBeLessThanOrEqual(6)
      if (env !== DESK) host.dispose()
    }
  })
  it('stands without who set what, and without when it is read', async () => {
    const w = insideWorker()
    w.cloud.refused = {
      '/activity': { status: 500, code: 'INTERNAL', message: 'no' },
      '/variables': { status: 500, code: 'INTERNAL', message: 'no' },
    }
    await open(inside(), 'shop-prod', {}, w)
    expect(read(host, 'wall-title')).toEqual(['Production is missing one secret'])
    expect(read(host, 'then').join()).toContain('doesn’t say when it is read')
  })
})

describe('giving a secret', () => {
  it('is held in production, sent once as a secret, and is nowhere else after', async () => {
    await open()
    expect(host.prop('value-field', 'keyboard')).toBe('password')
    expect(host.prop('give', 'enabled')).toBe(false)
    await host.type('value-field', VALUE)
    await hold(host, 'give', 200)
    expect(called(host, SAVE)).toEqual([])
    await hold(host, 'give')
    await host.tick(300)
    expect(called(host, SAVE)).toEqual([
      { environment_id: 'shop-prod', items: [{ from: 'typed', name: NAME, type: 'secret', value: VALUE }] },
    ])
    expect(said()).toEqual([`shop production has ${NAME} now`])
    expect(host.prop('value-field', 'value')).toBe('')
    expect(elsewhere(VALUE)).toBe(false)
    expect(heard(`plate:${NAME}:shop-prod`)).toBe(`${NAME} on production: set, not in use yet`)
  })
  it('says that what serves has the one before, and restarts who reads it', async () => {
    const w = await open()
    await host.type('value-field', VALUE)
    await hold(host, 'give')
    await host.tick(300)
    expect(read(host, 'wall-title')).toEqual(['One change is not in use yet'])
    expect(read(host, 'worth-says').join()).toContain('api and mailer still have the one before')
    await hold(host, 'restart')
    await host.tick(300)
    expect(w.cloud.writes.map((x) => [x.method, x.path])).toEqual([
      ['POST', '/teams/team-acme/environments/shop-prod/machines/groups/app/restart'],
    ])
  })
  it('sends nothing when somebody set it meanwhile, and says so', async () => {
    const of = inside()
    await open(of)
    await host.type('value-field', VALUE)
    of.values['shop-prod'][NAME] = { type: 'secret', value: SECRET, at: NOW - 1000, by: 'Leo' }
    await hold(host, 'give')
    await host.tick(300)
    expect(called(host, SAVE)).toEqual([])
    expect(said()).toEqual([`Somebody changed ${NAME} meanwhile. Nothing was sent.`])
  })
  it('sends nothing where whether somebody set it can’t be read', async () => {
    const w = insideWorker()
    const api = w.more['iii-cloud::api']
    let blind = false
    w.more['iii-cloud::api'] = (p, h) =>
      blind && String(p.path).endsWith('/variables') ? { status: 200, body: {} } : api(p, h)
    await open(undefined, undefined, undefined, w)
    await host.type('value-field', VALUE)
    blind = true
    await hold(host, 'give')
    await host.tick(300)
    expect(called(host, SAVE)).toEqual([])
    expect(said()).toEqual([`shop production didn’t get ${NAME}: iii cloud answered something this version can’t read`])
  })
  it('never repeats the value, whatever the answer says of it', async () => {
    const w = insideWorker()
    w.more[SAVE] = () => ({
      environment_id: 'shop-prod',
      results: [{ name: NAME, ok: false, error: { code: 'INVALID', message: `“${VALUE}” is not a key`, status: 422 } }],
    })
    await open(inside(), 'shop-prod', {}, w)
    await host.type('value-field', VALUE)
    await hold(host, 'give')
    await host.tick(300)
    expect(said()).toEqual([`shop production didn’t get ${NAME}: iii cloud didn’t take it`])
    expect(elsewhere(VALUE)).toBe(false)
  })
  it('says that an answer got lost, and not that it failed', async () => {
    const w = insideWorker()
    w.lost.add(SAVE)
    await open(inside(), 'shop-prod', {}, w)
    await host.type('value-field', VALUE)
    await hold(host, 'give')
    await host.tick(300)
    expect(said()).toEqual([`No answer about ${NAME} on shop production. It may have gone through.`])
    expect(heard(`plate:${NAME}:shop-prod`)).toContain('set')
  })
  it('forgets what was typed when another one is opened', async () => {
    await open()
    await host.type('value-field', VALUE)
    await pick('WAREHOUSE_KEY', 'shop-stg')
    expect(host.prop('value-field', 'value')).toBe('')
    expect(elsewhere(VALUE)).toBe(false)
  })
  it('makes a random one that nobody sees; over one that is there it is held everywhere', async () => {
    await open()
    await hold(host, 'random')
    await host.tick(300)
    expect(called(host, 'iii-cloud::secret::generate')).toEqual([{ environment_id: 'shop-prod', name: NAME }])
    await pick(NAME, 'shop-stg')
    expect(host.prop('random', 'text')).toBe('A new random one')
    await hold(host, 'random')
    await host.tick(300)
    expect(called(host, 'iii-cloud::secret::generate')[1]).toEqual({
      environment_id: 'shop-stg',
      name: NAME,
      replace: true,
    })
    expect(elsewhere('random-and-seen-by-nobody')).toBe(false)
  })
  it('makes none in the place of a key that somebody else gives', async () => {
    await open()
    await pick('WAREHOUSE_KEY', 'shop-stg')
    expect([there('random'), there('give')]).toEqual([false, true])
  })
  it('copies another environment’s by its id: the value never passes here', async () => {
    await open()
    await hold(host, 'copy-from')
    await host.tick(300)
    expect(called(host, SAVE)).toEqual([
      { environment_id: 'shop-prod', items: [{ from: 'copy', name: NAME, environment_id: 'shop-stg' }] },
    ])
  })
  it('is a tap outside production', async () => {
    const of = inside()
    delete of.values['shop-stg'][NAME]
    await open(of, 'shop-stg')
    await host.type('value-field', VALUE)
    await host.press('give')
    await host.tick(300)
    expect(called(host, SAVE)).toHaveLength(1)
  })
  it('sends the version that waited for it again', async () => {
    const w = await open(inside(), 'supp-prod')
    expect(there('send-again')).toBe(false)
    await host.type('value-field', VALUE)
    await hold(host, 'give')
    await host.tick(300)
    expect(host.prop('send-again', 'text')).toBe('Hold to send #88 again')
    await hold(host, 'send-again')
    await host.tick(300)
    expect(w.cloud.writes.map((x) => x.path)).toEqual(['/teams/team-acme/environments/supp-prod/deployments'])
    // It goes up as another one, and there it is.
    expect(host.deck.at(-1)).toMatchObject({ name: 'deploy', params: { env: 'supp-prod', id: 'dep-supp-prod-89' } })
    // It asked for nothing else, and nobody said yes to anything.
    expect(host.toasts.at(-1)?.text).toBe('It has what it waited for. It goes up as #89')
  })
  it('leads to what the version asks where that is more than values: no yes is given to what isn’t shown', async () => {
    const w = giveInside(worker(world()), inside())
    ;(w.cloud.deployments['supp-prod'][0].plan_issues as Json[]).push({
      code: 'RESOURCE_CONFIRMATION_REQUIRED',
      severity: 'block',
      kind: 'resolve_here',
      location: { file: 'worker-compose.yaml', path: 'containers.search', resource: 'search' },
    })
    host = await app(w, {})
    await host.mount('values', { id: 'supp-prod' })
    await host.tick(400)
    await host.press('missing-one')
    await host.type('value-field', VALUE)
    await hold(host, 'give')
    await host.tick(300)
    expect([there('send-again'), host.prop('see-asks', 'text')]).toEqual([false, 'See what #88 asks'])
    await host.press('see-asks')
    expect(host.deck.at(-1)).toMatchObject({ name: 'deploy', params: { env: 'supp-prod', id: 'dep-supp-prod-88' } })
    expect([w.cloud.writes, host.toasts.map((t) => t.text).join(' ')]).toEqual([
      [],
      expect.not.stringContaining('approved'),
    ])
  })
})

describe('a variable', () => {
  it('is there to be changed, and is sent only when it is another', async () => {
    await open()
    await pick('HTTP_TIMEOUT_MS', 'shop-prod')
    expect(host.prop('value-field', 'value')).toBe('5000')
    expect(host.prop('value-field', 'keyboard')).toBe('text')
    expect(host.prop('give', 'enabled')).toBe(false)
    expect(there('random')).toBe(false)
    await host.type('value-field', '10000')
    await hold(host, 'give')
    await host.tick(300)
    expect(called(host, SAVE)[0].items).toEqual([
      { from: 'typed', name: 'HTTP_TIMEOUT_MS', type: 'variable', value: '10000' },
    ])
    expect(heard('plate:HTTP_TIMEOUT_MS:shop-prod')).toBe('HTTP_TIMEOUT_MS on production: 10000, not in use yet')
  })
  it('that nobody has yet is a secret until the person says it is none', async () => {
    const of = inside()
    for (const e of ['shop-prod', 'shop-stg', 'shop-dev']) delete of.values[e][NAME]
    await open(of)
    expect(host.prop('value-field', 'keyboard')).toBe('password')
    await host.toggle('is-open')
    expect(host.prop('value-field', 'keyboard')).toBe('text')
    await host.type('value-field', 'plain')
    await hold(host, 'give')
    await host.tick(300)
    expect(called(host, SAVE)[0].items).toEqual([{ from: 'typed', name: NAME, type: 'variable', value: 'plain' }])
  })
})

describe('taking one away', () => {
  const KEY = 'WAREHOUSE_KEY'
  const gone = (env: string, name = KEY) => [
    'DELETE',
    `/teams/team-acme/environments/${env}/variables/${name}`,
    { confirm: name },
  ]
  const writes = (w: ReturnType<typeof insideWorker>) => w.cloud.writes.map((x) => [x.method, x.path, x.body])
  it('says what follows from it, is held in production, and is read again', async () => {
    const w = await open()
    await pick(KEY, 'shop-prod')
    await host.press('away')
    expect(read(host, 'away-says')).toEqual([
      'Without it stock can’t start. What serves goes on as it is until app restarts or the next deploy. ' +
        'The next deploy waits until it has one again. #214 is the last version that has it. ' +
        'Nobody can read it, so nobody can bring it back: it has to be given again.',
    ])
    // It stands in the place of the field: one thing at a time.
    expect([there('value-field'), host.prop('away-yes', 'text')]).toEqual([
      false,
      'Hold to take it away from production',
    ])
    await host.press('away-yes')
    expect(writes(w)).toEqual([])
    await hold(host, 'away-yes')
    await host.tick(300)
    expect(writes(w)).toEqual([gone('shop-prod')])
    expect(said().at(-1)).toBe(`shop production has no ${KEY} any more`)
    expect(heard(`plate:${KEY}:shop-prod`)).toBe(`${KEY} on production: missing`)
    expect([there('leaving'), there('value-field')]).toEqual([false, true])
  })
  it('is asked once more outside production, and may be kept', async () => {
    const w = await open(inside(), 'shop-stg')
    await pick(KEY, 'shop-stg')
    await host.press('away')
    await host.press('away-no')
    expect([there('leaving'), there('value-field')]).toEqual([false, true])
    await host.press('away')
    // The yes was for this one, and for no other.
    await pick(NAME, 'shop-stg')
    expect(there('leaving')).toBe(false)
    await pick(KEY, 'shop-stg')
    expect(there('leaving')).toBe(false)
    await host.press('away')
    expect(host.prop('away-yes', 'text')).toBe('Take it away from staging')
    await host.press('away-yes')
    await host.tick(300)
    expect(writes(w)).toEqual([gone('shop-stg')])
  })
  it('sends nothing when somebody gave it another meanwhile', async () => {
    const of = inside()
    const w = await open(of)
    await pick(KEY, 'shop-prod')
    await host.press('away')
    of.values['shop-prod'][KEY] = { type: 'secret', value: SECRET, at: NOW - 1000, by: 'Leo' }
    await hold(host, 'away-yes')
    await host.tick(300)
    expect(writes(w)).toEqual([])
    expect(said()).toEqual([`Somebody changed ${KEY} meanwhile. Nothing was sent.`])
  })
  it('says why iii cloud doesn’t let it go, as it says it, and what is there stays', async () => {
    const w = insideWorker()
    w.cloud.refused[`/variables/${KEY}`] = { status: 422, code: 'IN_USE', message: 'stock reads it in #212.' }
    await open(inside(), 'shop-prod', {}, w)
    await pick(KEY, 'shop-prod')
    await host.press('away')
    await hold(host, 'away-yes')
    await host.tick(300)
    expect(said()).toEqual([`shop production keeps ${KEY}: stock reads it in #212`])
    expect(heard(`plate:${KEY}:shop-prod`)).toContain('set')
  })
  it('says that an answer got lost, and reads what is there', async () => {
    const w = insideWorker()
    w.lost.add('iii-cloud::api::write')
    await open(inside(), 'shop-prod', {}, w)
    await pick(KEY, 'shop-prod')
    await host.press('away')
    await hold(host, 'away-yes')
    await host.tick(300)
    expect(said()).toEqual([`No answer about taking ${KEY} away. It may have gone through.`])
  })
  it('has no button where nothing is set, where the worker can’t write, or the role doesn’t allow it', async () => {
    await open()
    expect([there('give'), there('away')]).toEqual([true, false])
    host.dispose()
    const w = insideWorker()
    w.without.add('iii-cloud::api::write')
    await open(inside(), 'shop-prod', {}, w)
    await pick(KEY, 'shop-prod')
    expect([there('give'), there('away')]).toEqual([true, false])
    host.dispose()
    const of = inside()
    of.save = 'role'
    await open(of)
    await pick(KEY, 'shop-prod')
    expect([there('cant-set'), there('away')]).toEqual([true, false])
  })
  it('sends nobody to another page for it', async () => {
    await open()
    expect(read(host, 'no-values-out').join()).not.toMatch(/page|computer/)
  })
})

describe('who may', () => {
  it('says to ask an owner where the role doesn’t allow it, and has no button', async () => {
    const of = inside()
    of.save = 'role'
    await open(of)
    expect(there('missing-one')).toBe(false)
    await pick(NAME, 'shop-prod')
    expect(read(host, 'cant-set')).toEqual([
      'Only an owner or an admin changes production’s values. Ask an owner of the team.',
    ])
    expect(there('give')).toBe(false)
  })
  it('has no button for what the worker can’t', async () => {
    const w = insideWorker()
    w.without.add('iii-cloud::secret::generate')
    await open(inside(), 'shop-prod', {}, w)
    expect([there('give'), there('random')]).toEqual([true, false])
    host.dispose()
    w.without.add(SAVE)
    await open(inside(), 'shop-prod', {}, w)
    await pick(NAME, 'shop-prod')
    expect(read(host, 'cant-set').join()).toContain('too old for it')
  })
})

describe('wider', () => {
  it('tells its story in order beside the field on a fold', async () => {
    const of = inside()
    of.values['shop-prod'].HTTP_TIMEOUT_MS = { type: 'variable', value: '10000', at: at(0, 15, 11), by: 'Ana' }
    await open(of, 'shop-prod', FOLD)
    await pick('HTTP_TIMEOUT_MS', 'shop-prod')
    const story = read(host, 'story')
    expect(story[0]).toMatch(/^#\d+ took its values$/)
    expect(story.slice(1)).toEqual(['Ana set it', 'Then', 'api takes it with #214'])
  })
  it('has one open always on a desk, with who reads it and what else they read', async () => {
    await open(inside(), 'shop-stg', DESK)
    expect(there('worth')).toBe(true)
    await pick('WAREHOUSE_URL', 'shop-stg')
    expect(read(host, 'readers')).toEqual(['WHO READS IT', 'stock', 'also LOG_LEVEL, WAREHOUSE_KEY'])
    expect(read(host, 'set-when')).toContain('Leo')
  })
  it('asks each thing once', async () => {
    await open(inside(), 'shop-prod', DESK)
    const all = paths(host)
    expect(all.filter((p) => p.endsWith('/variables'))).toHaveLength(3)
    expect(called(host, 'iii-cloud::values')).toHaveLength(3)
  })
})

describe('more than one project', () => {
  const scope = async (i: number) => {
    await host.select('scope', i)
    await host.tick(600)
  }
  it('has every project under its name on a desk, each environment in its column', async () => {
    await open(inside(), 'shop-prod', DESK)
    await scope(1)
    expect(tagged(host, 'of:')).toEqual(['shop', 'courier', 'support'])
    expect(read(host, 'wall-title')).toEqual(['3 missing'])
    expect(read(host, 'of:support')).toEqual(['support', '3 names, 2 environments'])
    // docs asks for nothing: it has no rows, and no name over them.
    expect(read(host, 'wall-count')).toEqual(['11 names in 8 environments of 4 projects'])
  })
  it('has every production side by side on a fold, and never one plate for two secrets', async () => {
    const of = inside()
    of.values['supp-prod'].WAREHOUSE_KEY = { type: 'secret', value: SECRET, at: at(-2), by: 'Mira' }
    await open(of, 'shop-prod', FOLD)
    await scope(1)
    expect(read(host, 'wall')).toEqual(expect.arrayContaining(['shop', 'courier', 'support', 'docs']))
    expect(heard('plate:PUSH_KEY:cour-prod')).toBe('PUSH_KEY on courier: set')
    expect(heard('plate:PUSH_KEY:shop-prod')).toBe('PUSH_KEY on shop: not read here')
  })
  it('comes back to one project when another environment is picked', async () => {
    await open(inside(), 'shop-prod', DESK)
    await scope(1)
    await host.press('plate:PUSH_KEY:cour-stg')
    expect(read(host, 'worth-name')).toEqual(['PUSH_KEY'])
    expect(host.prop('copy-from', 'text')).toBe('Copy production’s')
    await scope(0)
    expect(tagged(host, 'of:')).toEqual([])
    expect(read(host, 'worth-name')).toEqual([NAME])
  })
  it('has no way to them where there is one project', async () => {
    const w = insideWorker()
    w.cloud.projects = w.cloud.projects.filter((p) => p.id === 'shop')
    await open(inside(), 'shop-prod', DESK, w)
    expect(there('scope')).toBe(false)
  })
})

describe('on a desk', () => {
  it('a filter leaves every name in its place and takes the plates of the others', async () => {
    await open(inside(), 'shop-prod', DESK)
    expect(tagged(host, 'filter:')).toEqual(['missing', 'unset', 'differ', 'secrets'])
    const before = tagged(host, 'value:')
    await host.press('filter:differ')
    expect(tagged(host, 'value:')).toEqual(before)
    expect(host.find('plate:SENDER:shop-prod').type).toBe('Text')
    expect(host.find('plate:WAREHOUSE_URL:shop-prod').type).toBe('Card')
    await host.press('filter:differ')
    expect(host.find('plate:SENDER:shop-prod').type).toBe('Card')
  })
  it('is walked with the arrows, over what is one plate', async () => {
    await open(inside(), 'shop-prod', DESK)
    const at = () => [read(host, 'worth-name')[0], host.prop('value-field', 'a11yLabel')]
    await host.shortcut('arrowdown')
    expect(at()).toEqual(['HTTP_TIMEOUT_MS', 'The value of HTTP_TIMEOUT_MS on production'])
    await host.shortcut('arrowright')
    await host.shortcut('arrowright')
    expect(at()[1]).toBe('The value of HTTP_TIMEOUT_MS on staging')
    await host.shortcut('arrowup')
    expect(at()).toEqual([NAME, `The value of ${NAME} on staging`])
  })
  it('copies from beside with a key, but never into production', async () => {
    const of = inside()
    delete of.values['shop-stg'][NAME]
    await open(of, 'shop-prod', DESK)
    await host.shortcut('c')
    expect(called(host, SAVE)).toEqual([])
    expect(said()[0]).toContain('it changes production')
    await host.shortcut('arrowright')
    await host.shortcut('c')
    await host.tick(300)
    expect(called(host, SAVE)).toEqual([
      { environment_id: 'shop-stg', items: [{ from: 'copy', name: NAME, environment_id: 'shop-dev' }] },
    ])
  })
  it('copies the names for a .env.example, and nothing they are worth', async () => {
    await open(inside(), 'shop-prod', DESK)
    await host.press('example')
    const text = String(host.clipboard)
    expect(text).toContain(`# api, mailer\n${NAME}=\n`)
    expect(text).not.toContain('5000')
  })
})

it('keeps what is typed while the page reads again', async () => {
  const of = inside()
  await open(of)
  await pick('HTTP_TIMEOUT_MS', 'shop-prod')
  await host.type('value-field', '7000')
  of.values['shop-prod'].WAREHOUSE_URL = { type: 'variable', value: 'https://wh3.acme.example', at: NOW, by: 'Leo' }
  await host.tick(6 * 60_000)
  expect(heard('plate:WAREHOUSE_URL:shop-prod')).toContain('wh3')
  expect(host.prop('value-field', 'value')).toBe('7000')
})

describe('text of strangers', () => {
  it('is on one line, without what turns it around', async () => {
    const w = insideWorker()
    const ask = w.more['iii-cloud::values']
    w.more['iii-cloud::values'] = (p, h) => {
      const all = ask(p, h) as Json
      const items = (all.items as Json[]).map((i) =>
        i.name === 'SENDER'
          ? { ...i, type: 'variable', in_cloud: 'set', value: 'a\u202Eb\nc'.repeat(200), updated_at: iso(NOW) }
          : i,
      )
      return { ...valuesOf(String(p.environment_id), items) }
    }
    await open(inside(), 'shop-prod', {}, w)
    const text = String(heard('plate:SENDER:shop-prod'))
    expect(text).not.toMatch(/[\u202E\n]/)
    expect(text.length).toBeLessThan(400)
    // Only its beginning is known here: it isn't offered to be changed.
    await pick('SENDER', 'shop-prod')
    expect(host.prop('value-field', 'value')).toBe('')
    expect(there('not-whole')).toBe(true)
  })
})
