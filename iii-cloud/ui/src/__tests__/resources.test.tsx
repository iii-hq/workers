// The Resources tab: how the list groups (Postgres by server, database and schema; the rest by kind), a row's state and
// readers, the peek's facts (never a password, never the temporary-credential route), each change behind its
// confirmation with its exact write, and the tab and route.
import { describe, expect, it } from 'vitest'
import { apiPath, base, ENV } from '../fixtures/base'
import { board, cache, external, pg, queue, resourcesAnswers, unused, uploads } from '../fixtures/resources'
import {
  anchorOf,
  canForce,
  connectionNames,
  databasesOf,
  dataOf,
  inventory,
  needsAttention,
  readingOf,
  serversOf,
  stateOf,
} from '../resourceModel'
import { PLACE_LABEL, pathOf, routeFromContext } from '../route'
import type { CloudResource } from '../types'
import { btn, byText, click, cloudAnswers, ctx, el, flush, mount, place, tab, text, type, usePage } from './util'

usePage()

const open = async (extra: Record<string, unknown> = {}) => {
  const h = await mount(base, ctx({ at: 'resources', env: ENV.id }), {
    ...cloudAnswers({ ...resourcesAnswers(), ...extra }),
    'iii-cloud::api::write': () => ({ status: 202, body: { id: 'rot-1' } }),
  })
  for (let i = 0; i < 4; i++) await flush()
  return h
}
const writes = (h: Awaited<ReturnType<typeof open>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload ?? {})
const buttons = () => [...el.querySelectorAll('button')].map((b) => b.textContent?.trim() ?? '')

describe('grouping', () => {
  const { databases, rest } = databasesOf(board.resources, ENV.id)

  it('a managed Postgres is one database with its schemas and the connections in each', () => {
    expect(databases).toHaveLength(1)
    const [d] = databases
    expect(d.name).toBe('primary')
    expect(d.connections.map((c) => [c.alias, c.schema])).toEqual([
      ['audit_log', 'audit'],
      ['primary', 'public'],
    ])
    expect(d.schemas.map((s) => [s.name, s.connections.map((c) => c.alias), s.bytes])).toEqual([
      ['public', ['primary'], 41_943_040],
      ['audit', ['audit_log'], 1_048_576],
    ])
    expect(serversOf(databases).map((s) => s.tier)).toEqual(['shared'])
  })

  it('the rest keeps its kinds, the external database among them', () => {
    expect(rest.map((r) => r.id)).toEqual(['res-uploads', 'res-queue', 'res-cache', 'res-exports', 'res-supabase'])
  })

  it('one item per alias with one id is one database; a request is not grouped', () => {
    const two = [pg, { ...pg, alias: 'audit_log' }, { ...pg, id: 'req', status: 'planned' as const }]
    const g = databasesOf(two, ENV.id)
    expect(g.databases).toHaveLength(1)
    expect(g.rest.map((r) => r.id)).toEqual(['req'])
    const dedicated = databasesOf(
      [
        { ...pg, tier: 'dedicated' },
        { ...pg, id: 'b' },
      ],
      ENV.id,
    )
    expect(serversOf(dedicated.databases).map((s) => s.tier)).toEqual(['shared', 'dedicated'])
  })

  it('the lead counts servers, databases, schemas and the kinds', () => {
    expect(inventory(serversOf(databases), databases, rest)).toBe(
      '1 Postgres server with 1 database and 2 schemas · 2 buckets · 1 queue · 1 cache · 1 other database',
    )
  })

  it('states, attention and the words of a row', () => {
    expect(stateOf(pg)).toEqual(['ok', 'Ready'])
    expect(stateOf(unused)).toEqual(['warn', 'Unused'])
    expect(stateOf(external)).toEqual(['idle', 'Connection set'])
    expect(stateOf({ ...external, connection: [{ name: 'X', status: 'missing', source: 'ui' }] })[1]).toBe(
      'Connection missing',
    )
    expect(stateOf({ ...pg, read_only_since: '2026-12-01T00:00:00Z' })[1]).toBe('Read-only')
    expect(board.resources.filter(needsAttention).map((r) => r.id)).toEqual(['res-exports'])
    expect(needsAttention({ ...pg, reading: { ...pg.reading!, busiest_login: { connections: 21, limit: 25 } } })).toBe(
      true,
    )
    expect(readingOf(pg)).toMatchObject({ main: '5 of 25 connections', side: '46 MiB' })
    expect(readingOf(queue)).toEqual({ main: '12 ready', side: '3 unacked' })
    expect(readingOf(uploads)).toEqual({ main: '3 MiB', side: '42 objects' })
    expect(readingOf(cache).main).toBe('256 MiB memory')
    expect(dataOf(uploads, [])).toBe('CORS my-app.iii.cloud')
    expect(dataOf(pg, ['staging'])).toBe('Shared with staging · platform recovery 7 days')
  })

  it('names a worker reads, and where a schema is added', () => {
    expect(connectionNames('database', 'audit-log')).toEqual([
      'DATABASE_AUDIT_LOG_URL',
      'DATABASE_AUDIT_LOG_DIRECT_URL',
    ])
    expect(anchorOf(databases[0])).toBe('primary')
    expect(anchorOf({ ...databases[0], resource: { ...pg, status: 'failed' } })).toBeUndefined()
    expect(anchorOf(databases[0], [{ alias: 'primary', anchor: 'audit_log' }])).toBe('audit_log')
  })

  it('a force revoke is offered only to a stalled rotation whose delivery is done', () => {
    const rotation: NonNullable<CloudResource['rotation']> = {
      id: 'r',
      state: 'stalled',
      credential_id: 'cred-owner',
      generation: 2,
      delivery_done: true,
      overlap_until: null,
      affected_deployment_ids: ['d1'],
    }
    expect(canForce({ ...pg, rotation })).toBe(true)
    expect(canForce({ ...pg, rotation: { ...rotation, delivery_done: false } })).toBe(false)
    expect(canForce({ ...pg, rotation: { ...rotation, state: 'delivering' } })).toBe(false)
  })
})

describe('the tab and the route', () => {
  it('Resources sits between Logs and Secrets & variables, and is a route', async () => {
    await open()
    const labels = [...el.querySelectorAll('.cl-tabs [role=tab]')].map((t) => t.firstChild?.textContent)
    expect(labels.indexOf('Resources')).toBe(labels.indexOf('Secrets & variables') - 1)
    expect(labels.indexOf('Logs')).toBeLessThan(labels.indexOf('Resources'))
    expect(place()).toBe('Resources')
    expect(routeFromContext({ at: 'resources', env: 'e' })).toEqual({ at: 'resources', env: 'e' })
    expect(PLACE_LABEL.resources).toBe('Resources')
    expect(pathOf({ at: 'resources', env: ENV.id }, base).at(-1)?.label).toBe('Resources')
  })

  it('the tab opens the page', async () => {
    const h = await mount(base, ctx({ at: 'env', env: ENV.id }), cloudAnswers(resourcesAnswers()))
    await click(tab('Resources'))
    for (let i = 0; i < 4; i++) await flush()
    expect(place()).toBe('Resources')
    expect(h.calls.some((c) => String(c.payload?.path).endsWith('/resources'))).toBe(true)
  })
})

describe('the page', () => {
  it('draws the head, the filters with counts and the groups', async () => {
    await open()
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Resources')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('production')
    const chips = [...el.querySelectorAll('.cl-ftab')].map((c) => c.textContent)
    expect(chips).toEqual(['All6', 'Managed5', 'Needs attention1', 'External1'])
    const regions = [...el.querySelectorAll('[role=region]')].map((r) => r.getAttribute('aria-label'))
    expect(regions).toContain('Postgres · Shared server')
    expect(regions).toEqual(
      expect.arrayContaining([
        'Storage in production',
        'RabbitMQ in production',
        'Redis in production',
        'Other databases in production',
      ]),
    )
    expect(el.querySelector('[data-schema=audit]')?.textContent).toContain('audit_log')
    // Who uses it, as chips.
    expect(el.querySelector('[data-resource=default] .cl-chip')?.textContent).toBe('api')
    expect(text()).toContain('Unused')
  })

  it('a filter narrows the groups', async () => {
    await open()
    await click(btn('External1'))
    expect(el.querySelector('[data-database]')).toBeNull()
    expect(el.querySelector('[data-resource=supabase]')).not.toBeNull()
    expect(el.querySelector('[data-resource=uploads]')).toBeNull()
  })

  it('the first row is open; Connect has the names, never a password, and nothing asks for a temporary credential', async () => {
    const h = await open()
    const peek = el.querySelector('.cl-peek')!
    expect(peek.textContent).toContain('DATABASE_PRIMARY_URL')
    expect(peek.textContent).toContain('DATABASE_PRIMARY_DIRECT_URL')
    expect(peek.textContent).toContain('Login of audit_log')
    expect(peek.textContent).toContain('Rotated')
    expect(peek.textContent).toContain('Latest reading')
    expect(peek.textContent).toContain('5 of 25 connections')
    expect(peek.textContent).toContain('Shared with another environment')
    expect(el.querySelector('input[type=password]')).toBeNull()
    expect(text().toLowerCase()).not.toContain('temporary')
    expect(h.calls.some((c) => String(c.payload?.path).includes('temporary-credential'))).toBe(false)
  })

  it('an external resource says how the app reaches it and has no action', async () => {
    await open()
    await click(el.querySelector('[data-resource=supabase] .rs-sum'))
    const peek = el.querySelector('[data-resource=supabase] .cl-peek')!
    expect(peek.textContent).toContain('DATABASE_SUPABASE_URL')
    expect(peek.textContent).toContain('optional')
    expect(peek.textContent).toContain('does not run it')
    expect(el.querySelector('[data-resource=supabase] .cl-peek-actions')).toBeNull()
  })

  it('says iii cloud did not answer, with Try again', async () => {
    await mount(base, ctx({ at: 'resources', env: ENV.id }), cloudAnswers({}))
    for (let i = 0; i < 4; i++) await flush()
    expect(el.querySelector('.rs')?.textContent).toContain('Try again')
    expect(el.querySelector('.rs .cl-ftabs')).toBeNull()
  })

  it('says there are none yet', async () => {
    await open({ [apiPath('/resources')]: { resources: [] } })
    expect(text()).toContain('No resources in production yet')
  })
})

describe('the changes are the person’s, each behind a confirmation', () => {
  it('Rotate credentials names who restarts and rotates the connection’s own login', async () => {
    const h = await open()
    expect(buttons()).toContain("Rotate audit_log's login")
    await click(btn("Rotate audit_log's login"))
    const dialog = el.querySelector('[role=dialog]')!
    expect(dialog.textContent).toContain('Restarts with the new password: api, billing')
    expect(dialog.textContent).toContain('Only this login changes')
    expect(writes(h)).toHaveLength(0)
    await click(btn('Rotate credentials'))
    await flush()
    const [w] = writes(h)
    expect(w).toMatchObject({
      method: 'POST',
      path: apiPath('/resources/res-db/rotate-credentials'),
      body: { credential_id: 'cred-audit' },
    })
    expect(el.querySelector('[role=dialog]')).toBeNull()
  })

  it('a shared login says the other environments are redeployed too', async () => {
    await open()
    await click(btn("Rotate primary's login"))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('another environment is redeployed too')
  })

  it('Cancel writes nothing', async () => {
    const h = await open()
    await click(btn("Rotate primary's login"))
    await click(btn('Cancel'))
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(writes(h)).toHaveLength(0)
  })

  it('a refusal stays in the dialog', async () => {
    const h = await mount(base, ctx({ at: 'resources', env: ENV.id }), {
      ...cloudAnswers(resourcesAnswers()),
      'iii-cloud::api::write': () => {
        throw Object.assign(new Error('Only Owners and Admins rotate credentials.'), { code: 'FORBIDDEN', status: 403 })
      },
    })
    for (let i = 0; i < 4; i++) await flush()
    await click(btn("Rotate primary's login"))
    await click(btn('Rotate credentials'))
    await flush()
    expect(el.querySelector('[role=dialog]')).not.toBeNull()
    expect(el.querySelector('[role=dialog] [role=alert], [role=dialog] [data-variant]')).not.toBeNull()
    expect(writes(h)).toHaveLength(1)
  })

  it('Force revoke lists the releases the API reports and sends the exact confirmation', async () => {
    const stalled: CloudResource = {
      ...pg,
      rotation: {
        id: 'rot-9',
        state: 'stalled',
        credential_id: 'cred-owner',
        generation: 3,
        delivery_done: true,
        overlap_until: null,
        affected_deployment_ids: ['11111111-aaaa-bbbb-cccc-000000000001'],
      },
    }
    const h = await open({ [apiPath('/resources')]: { resources: [stalled] } })
    // A rotation is under way: no new one.
    const rotates = [...el.querySelectorAll<HTMLButtonElement>('.cl-peek-actions button')].filter((b) =>
      b.textContent?.startsWith('Rotate'),
    )
    expect(rotates.length).toBeGreaterThan(0)
    expect(rotates.every((b) => b.disabled)).toBe(true)
    await click(btn('Force revoke the old login'))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('11111111')
    await click(btn('Force revoke'))
    await flush()
    expect(writes(h)[0]).toMatchObject({
      path: apiPath('/resources/res-db/rotate-credentials'),
      body: {
        credential_id: 'cred-owner',
        force: true,
        confirm_impact: true,
        affected_deployment_ids: ['11111111-aaaa-bbbb-cccc-000000000001'],
      },
    })
  })

  it('+ Schema asks for a valid name first, then adds it on the owner login’s alias', async () => {
    const h = await open()
    await click(btn('Schema'))
    const confirm = () => btn('Add schema') as HTMLButtonElement
    expect(confirm().disabled).toBe(true)
    await type(el.querySelector('input[aria-label="Schema name"]'), 'public')
    expect(text()).toContain("Postgres's own name")
    expect(confirm().disabled).toBe(true)
    await type(el.querySelector('input[aria-label="Schema name"]'), 'reports')
    expect(confirm().disabled).toBe(false)
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('DATABASE_REPORTS_URL')
    await click(confirm())
    await flush()
    expect(writes(h)[0]).toMatchObject({
      method: 'POST',
      path: apiPath('/resources'),
      body: { kind: 'database', alias: 'reports', placement: 'schema', anchor: 'primary' },
    })
  })

  it('Bind connects an unused bucket under an alias', async () => {
    const h = await open()
    await click(el.querySelector('[data-resource=exports] .rs-sum'))
    await click(btn('Bind an alias'))
    await type(el.querySelector('input[aria-label="Alias"]'), 'exports')
    await click(btn('Bind alias'))
    await flush()
    expect(writes(h)[0]).toMatchObject({
      path: apiPath('/resources/res-exports/bind'),
      body: { alias: 'exports' },
    })
  })

  it('Detach says data stays, then detaches that alias only', async () => {
    const h = await open()
    await click(btn('Detach audit_log'))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('The data stays')
    await click(btn('Detach alias'))
    await flush()
    expect(writes(h)[0]).toMatchObject({
      path: apiPath('/resources/res-db/detach'),
      body: { alias: 'audit_log' },
    })
  })

  it('no change is offered on a resource that is leaving or planned', async () => {
    await open({ [apiPath('/resources')]: { resources: [{ ...uploads, status: 'deleting' }] } })
    expect(el.querySelector('.cl-peek-actions')).toBeNull()
    expect(byText('button', 'Rotate credentials')).toBeUndefined()
  })
})

describe('after a refused Force revoke', () => {
  it('reads the resources again and the dialog lists what iii cloud reports now', async () => {
    const rot = (ids: string[]) => ({
      id: 'rot-9',
      state: 'stalled' as const,
      credential_id: 'cred-owner',
      generation: 3,
      delivery_done: true,
      overlap_until: null,
      affected_deployment_ids: ids,
    })
    const answers = cloudAnswers(resourcesAnswers())
    let reads = 0
    const h = await mount(base, ctx({ at: 'resources', env: ENV.id }), {
      'iii-cloud::api': (p: Record<string, unknown>) => {
        if (String(p.path) !== apiPath('/resources')) return (answers['iii-cloud::api'] as (p: object) => unknown)(p)
        reads += 1
        const ids = reads === 1 ? ['11111111-aaaa-bbbb-cccc-000000000001'] : ['22222222-aaaa-bbbb-cccc-000000000002']
        return { status: 200, body: { resources: [{ ...pg, rotation: rot(ids) }] } }
      },
      'iii-cloud::api::write': () => {
        throw Object.assign(new Error('The list of releases changed.'), { code: 'CONFLICT', status: 409 })
      },
    })
    for (let i = 0; i < 4; i++) await flush()
    await click(btn('Force revoke the old login'))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('11111111')
    await click(btn('Force revoke'))
    for (let i = 0; i < 3; i++) await flush()
    expect(reads).toBeGreaterThan(1)
    const d = el.querySelector('[role=dialog]')?.textContent
    expect(d).toContain('22222222')
    expect(d).not.toContain('11111111')
    expect(writes(h)).toHaveLength(1)
  })
})
