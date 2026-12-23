/** The wall of values, before it is drawn. */
import { describe, expect, it } from 'vitest'
import type { Act, Deployment, Env } from '../src/model/api'
import {
  awayText,
  columnsOf,
  type Plate,
  type Reads,
  readReads,
  runsOf,
  type Side,
  stepFrom,
  thenText,
  wallOf,
  wallTitle,
} from '../src/model/plates'
import { anyTextWorks, readValues } from '../src/model/values'
import { item, valuesOf } from './values'
import { at, iso, type Json } from './world'

const env = (id: string, more: Partial<Env> = {}): Env =>
  ({ id, name: id, production: id === 'production', current: null, latest: null, ...more }) as Env
const serves = (finished: number, more: Partial<Deployment> = {}): Deployment =>
  ({
    id: 'd',
    number: 88,
    status: 'succeeded',
    stages: [],
    asks: [],
    createdAt: finished,
    finishedAt: finished,
    ...more,
  }) as unknown as Deployment
const side = (e: Env, items: Json[], reads: [string, Partial<Reads>][] = []): Side => ({
  env: e,
  values: readValues(valuesOf('shop-prod', items)),
  reads: new Map(reads.map(([n, r]) => [n, { when: null, groups: [], readers: [], ...r }])),
  waits: e.latest?.status === 'needs_action' ? e.latest : null,
})
const acts = (...all: [string, string, string, number, string][]): Act[] =>
  all.map(([type, environmentId, who, t, summary], i) => ({
    id: `a${i}`,
    at: t,
    who,
    by: 'person',
    person: 'x',
    environmentId,
    type,
    summary,
  }))
const plate = (rows: ReturnType<typeof wallOf>, name: string, id: string) =>
  rows.find((r) => r.name === name)?.plates.get(id)

describe('what each environment has', () => {
  it('says a variable, and of a secret only who set it and when', () => {
    const rows = wallOf(
      [
        side(env('production'), [
          item('TIMEOUT', '5000', { updated_at: iso(at(-3)) }),
          item('KEY', '*', { updated_at: iso(at(-2)) }),
        ]),
      ],
      'production',
      acts(['secret.set', 'production', 'Ana', at(-2), 'Set the secret KEY in production.']),
    )
    expect(plate(rows, 'TIMEOUT', 'production')).toMatchObject({ kind: 'set', text: '5000', by: null })
    expect(plate(rows, 'KEY', 'production')).toMatchObject({ kind: 'set', text: '', at: at(-2), by: 'Ana' })
  })
  it('doesn’t name who set the one before, nor who set a name that begins like it', () => {
    const rows = wallOf(
      [side(env('production'), [item('KEY', '*', { updated_at: iso(at(-1)) })])],
      'production',
      acts(
        ['secret.set', 'production', 'Leo', at(-1), 'Set the secret KEY_ID in production.'],
        ['secret.set', 'staging', 'Leo', at(-1), 'Set the secret KEY in staging.'],
        ['secret.set', 'production', 'Mira', at(-9), 'Set the secret KEY in production.'],
      ),
    )
    expect(plate(rows, 'KEY', 'production')?.by).toBe(null)
  })
  it('puts what is missing first, and tells a default, a bare one and one its code doesn’t read apart', () => {
    const rows = wallOf(
      [
        side(env('production'), [
          item('A', '1'),
          item('LOG_LEVEL', null),
          item('MAYBE', null, { need: 'optional' }),
          item('NEEDED', null),
        ]),
        side(env('staging'), [item('A', '1'), item('NEW', '2'), item('LOG_LEVEL', 'debug')]),
      ],
      'production',
      [],
    )
    expect(rows.map((r) => r.name)).toEqual(['NEEDED', 'A', 'LOG_LEVEL', 'MAYBE', 'NEW'])
    const kinds = Object.fromEntries(rows.map((r) => [r.name, r.plates.get('production')?.kind]))
    expect(kinds).toEqual({ NEEDED: 'missing', A: 'set', LOG_LEVEL: 'default', MAYBE: 'bare', NEW: 'absent' })
    expect(plate(rows, 'LOG_LEVEL', 'production')?.text).toBe('info')
  })
  it('knows a name only the version that waits asks for', () => {
    const waiting = serves(at(0), { status: 'needs_action', asks: [{ code: 'SECRET_MISSING', name: 'NEW_KEY' }] })
    const rows = wallOf([side(env('production', { latest: waiting }), [item('A', '1')])], 'production', [])
    expect(rows[0]).toMatchObject({ name: 'NEW_KEY', secret: true, known: false })
    expect(wallTitle(rows, env('production'))).toBe('Production is missing one secret')
    // Of another it says whose it speaks of: something is missing on the same wall.
    expect(wallTitle(rows, env('staging'))).toBe('Nothing is missing on staging')
  })
  it('never carries the default of a name that is a secret somewhere', () => {
    const rows = wallOf(
      [
        side(env('production'), [item('KEY', null, { need: 'has_default', default: 'sk_example' })]),
        side(env('staging'), [item('KEY', '*')]),
      ],
      'production',
      [],
    )
    expect(plate(rows, 'KEY', 'production')).toMatchObject({ kind: 'default', text: '' })
  })
})

describe('a value that isn’t in use yet', () => {
  const late = (set: number, reads: Partial<Reads>, more: Act[] = []) => {
    const e = env('production', { current: serves(at(-1)) })
    const rows = wallOf([side(e, [item('A', '1', { updated_at: iso(set) })], [['A', reads]])], 'production', more)
    return plate(rows, 'A', 'production')?.late
  }
  const app: Partial<Reads> = { when: 'restart', groups: ['app', 'live'] }
  it('was set after what serves took its values', () => {
    expect(late(at(0), app)).toBe(true)
    expect(late(at(-2), app)).toBe(false)
    expect(late(at(0), { when: 'deploy' })).toBe(true)
    expect(late(at(0), { when: 'live' })).toBe(false)
    expect(late(at(0), {})).toBe(false)
  })
  it('is in use once every group that reads it restarted, and not before', () => {
    const again = (group: string, t: number) =>
      acts(['group.restart', 'production', 'Ana', t, `Restarted the group ${group} in production.`])
    expect(late(at(0), app, again('app', at(0, 1)))).toBe(true)
    expect(late(at(0), app, [...again('app', at(0, 1)), ...again('live', at(0, 1))])).toBe(false)
    expect(late(at(0), app, [...again('app', at(-1)), ...again('live', at(-1))])).toBe(true)
  })
})

describe('the plates of a row', () => {
  it('are one where environments have the same variable, and never for secrets', () => {
    const [a, b, c] = [env('production'), env('staging'), env('dev')]
    const of = (value: string, third = value) =>
      wallOf(
        [side(a, [item('A', value)]), side(b, [item('A', value)]), side(c, [item('A', third)])],
        'production',
        [],
      )[0]
    const ids = ['production', 'staging', 'dev']
    const shape = (row: ReturnType<typeof of>, slots: (string | null)[] = ids) => runsOf(row, slots).map((r) => r.ids)
    expect(shape(of('1'))).toEqual([ids])
    expect(shape(of('1', '2'))).toEqual([['production', 'staging'], ['dev']])
    const long = 'x'.repeat(300)
    expect(shape(of(`${long}1`, `${long}2`))).toEqual([['production', 'staging'], ['dev']])
    expect(shape(of('*'))).toEqual([['production'], ['staging'], ['dev']])
    // A secret here and a variable there: two secrets are still two.
    const mixed = wallOf([side(a, [item('A', '1')]), side(b, [item('A', '*')]), side(c, [item('A', '*')])], null, [])[0]
    expect(shape(mixed)).toEqual([['production'], ['staging'], ['dev']])
    expect(['production', 'staging'].map((e) => mixed.plates.get(e)?.secret)).toEqual([false, true])
    // A column its project has no environment for parts them too.
    expect(runsOf(of('1'), ['production', null, 'staging'])).toEqual([
      { from: 0, ids: ['production'] },
      { from: 1, ids: [] },
      { from: 2, ids: ['staging'] },
    ])
  })
  it('stay within the columns there is room for, with the one on screen among them', () => {
    const all = ['dev', 'staging', 'production', 'preview'].map((id) => env(id))
    expect(columnsOf(all, 'dev', 3).map((e) => e.id)).toEqual(['production', 'dev', 'staging'])
    expect(columnsOf(all, 'preview', 3).map((e) => e.id)).toEqual(['production', 'dev', 'preview'])
  })
})

describe('a step on the wall', () => {
  const rows = wallOf(
    [side(env('production'), [item('A', '1'), item('B', '1')]), side(env('staging'), [item('A', '1'), item('B', '2')])],
    null,
    [],
  )
  const sections = [
    { id: 'one', rows, slots: ['production', 'staging'] },
    { id: 'two', rows: wallOf([side(env('other'), [item('C', '1')])], null, []), slots: ['other', null] },
  ]
  it('stays on the wall, and goes to the last column a project has', () => {
    const step = (name: string, at: string, dx: number, dy: number) => stepFrom(sections, { name, env: at }, dx, dy)
    expect(step('A', 'production', 1, 0)).toEqual({ name: 'A', env: 'production' })
    expect(step('B', 'production', 1, 0)).toEqual({ name: 'B', env: 'staging' })
    expect(step('B', 'staging', 0, 1)).toEqual({ name: 'C', env: 'other' })
    expect(step('C', 'other', 0, 1)).toEqual({ name: 'C', env: 'other' })
    expect(step('A', 'production', 0, -1)).toEqual({ name: 'A', env: 'production' })
    expect(stepFrom(sections, null, 0, 1)).toEqual({ name: 'A', env: 'production' })
    expect(stepFrom([], null, 0, 1)).toBe(null)
  })
})

describe('when it is read', () => {
  const of = (applies: unknown) =>
    readReads({ variables: [{ name: 'A', applies, required_by: ['api'] }] })?.get('A') as Reads
  it('is what iii cloud says, and that it doesn’t say', () => {
    expect(thenText(of('live'))).toBe('api takes it at once. Nothing restarts.')
    expect(thenText(of('after_restart:app,live'))).toContain('api reads it after a restart')
    // Nobody says who reads it: then the groups that would restart.
    expect(thenText({ when: 'restart', groups: ['app', 'live'], readers: [] })).toContain(
      'app and live read it after a restart',
    )
    expect(thenText(of('next_deployment'))).toContain('What serves goes on as it is')
    expect(thenText(of(null))).toContain('doesn’t say')
    expect(readReads({})).toBe(null)
  })
})

describe('what follows when it is taken away', () => {
  const reads = (applies: string) => readReads({ variables: [{ name: 'A', applies, required_by: ['api'] }] })?.get('A')
  const says = (
    more: Json,
    plate: Partial<Plate> = {},
    by: ReturnType<typeof reads> | null = reads('after_restart:app'),
    readers: readonly string[] = ['api'],
    e: Partial<Env> = {},
    going: Deployment | null = null,
  ) => {
    const v = readValues({ environment_id: 'production', items: [item('A', '*', more)] })?.values[0]
    const p = { kind: 'set', secret: true, text: '', raw: null, at: 5, by: null, late: false, ...plate } as Plate
    return awayText({ status: 'active', current: serves(10), ...e } as Env, v, p, readers, by ?? undefined, going)
  }
  it('is that who needs it can’t start, and when', () => {
    expect(says({ need: 'required' })).toMatch(
      /^Without it api can’t start\. What serves goes on as it is until app restarts or the next deploy\. The next deploy waits/,
    )
    expect(says({ need: 'required' }, {}, reads('live'))).toContain('That counts at once.')
    expect(says({ need: 'required' }, {}, reads('next_deployment'))).toContain('as it is until the next deploy.')
    const coming = (finishedAt: number | null) =>
      serves(0, { number: 89, stages: [{ name: 'config_secrets', finishedAt }] as unknown as Deployment['stages'] })
    const on = reads('next_deployment')
    expect(says({}, {}, on, ['api'], {}, coming(null))).toMatch(/until #89 goes live\..*#88 is the last version/)
    // It took its values already: it has this one too.
    expect(says({}, {}, on, ['api'], {}, coming(9))).toMatch(/until the next deploy\..*#89 is the last version/)
  })
  it('is what the code takes instead, and never says a secret’s', () => {
    expect(says({ need: 'has_default', default: '30' }, { secret: false })).toMatch(/^Without it api takes “30”\./)
    expect(says({ need: 'has_default', default: '30' })).toMatch(/^Without it api takes what the code says\./)
    expect(says({ need: 'optional' })).toMatch(/^api works without it\./)
    // Nobody reads it, which the page has said: nothing follows but that it is gone.
    expect(says({}, {}, undefined, [])).toMatch(/^#88 is the last version that has it\. Nobody can read it/)
  })
  it('names the last version that has it only when that is known', () => {
    expect(says({})).toContain('#88 is the last version that has it.')
    expect(says({}, { late: true })).toContain('#88 doesn’t have this one yet.')
    expect(says({}, { at: null })).not.toContain('#88')
    expect(says({}, {}, null)).not.toContain('#88')
    expect(says({}, {}, undefined, ['api'], { current: null })).not.toMatch(/#|What serves/)
    expect(says({}, {}, undefined, ['api'], { status: 'stopped' })).not.toMatch(/#|What serves/)
  })
  it('says that a secret can’t come back', () => {
    expect(says({})).toContain('nobody can bring it back')
    expect(says({}, { secret: false })).toMatch(/This can’t be undone\.$/)
  })
})

it('makes a value only for what any random text is good for, never in the place of somebody else’s key', () => {
  for (const name of [
    ...[
      'LOYALTY_SIGNING_KEY',
      'GIFT_CARD_SIGNING_KEY',
      'SESSION_SECRET',
      'ENCRYPTION_KEY',
      'JWT_SECRET',
      'COOKIE_SECRET',
    ],
    ...['PASSWORD_SALT', 'WEB_HMAC', 'session_secret'],
  ])
    expect([name, anyTextWorks(name)]).toEqual([name, true])
  for (const name of [
    // Somebody else gives it, whatever it is called.
    ...['RESEND_API_KEY', 'CHAT_WEBHOOK_SECRET', 'STRIPE_SIGNING_SECRET', 'SLACK_SIGNING_SECRET', 'GITHUB_TOKEN'],
    ...['OAUTH_CLIENT_SECRET', 'SENTRY_DSN', 'SESSION_STORE_URL', 'SIGNING_WEBHOOK_SECRET', 'SESSION_TOKEN'],
    // One half of a pair, a length of time, a name.
    ...['JWT_PUBLIC_KEY', 'JWT_PRIVATE_KEY', 'SESSION_TTL', 'COOKIE_DOMAIN', 'ENCRYPTION_ALGORITHM'],
    // In doubt.
    ...['PUSH_KEY', 'ADMIN_PASSWORD', 'SECRET', 'CREDENTIAL_KEY'],
  ])
    expect([name, anyTextWorks(name)]).toEqual([name, false])
})
