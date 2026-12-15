// The data layer: the paths and bodies of every read and change, the period and day handling, and the approval of a
// held plan (what the console's `approvalOf` and `createDeployment` do).
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import {
  addDomain,
  addSchema,
  applyConfig,
  approvalOf,
  bindResource,
  checkDomain,
  createDeployment,
  deploymentRequest,
  detachResource,
  query,
  removeDomain,
  restartEngine,
  restartGroup,
  restoreConfigVersion,
  rotateCredentials,
  saveConfigDraft,
  setPostgresLayout,
  setPostgresTier,
  setUseExisting,
  startEnvironment,
  startOfLocalDay,
  stopEnvironment,
  useConfigDiff,
  useDeploymentStats,
  useLogFacets,
  usePlan,
  useProjectsSummary,
  useTraffic,
  utcOffsetMinutes,
} from '../cloudData'
import { apiPath, base, ENV, TEAM } from '../fixtures/base'
import { cloudData, held, heldCommit } from '../fixtures/cloud-data'
import { fakeHost } from './host'
import { cloudAnswers, flush, root, usePage } from './util'

usePage()

const writes = (h: ReturnType<typeof fakeHost>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload ?? {})
const reads = (h: ReturnType<typeof fakeHost>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => c.payload ?? {})
const accepted = () => ({ 'iii-cloud::api::write': () => ({ status: 202, body: {} }) })

describe('query and the person-day helpers', () => {
  it('drops what has no value', () => {
    expect(query({ a: '1', b: undefined, c: '', d: null, e: 0 })).toBe('?a=1&e=0')
    expect(query({})).toBe('')
  })

  it("midnight and the offset are the person's own, east of UTC positive", () => {
    const now = new Date(2026, 11, 14, 17, 30)
    expect(new Date(startOfLocalDay(now)).getTime()).toBe(new Date(2026, 11, 14).getTime())
    expect(utcOffsetMinutes(now)).toBe(-now.getTimezoneOffset())
  })
})

function Reads(p: { host: Host; seen: Record<string, unknown> }) {
  p.seen.summary = useProjectsSummary(p.host, base, '1h', '2026-12-14T03:00:00.000Z')
  p.seen.traffic = useTraffic(p.host, base, ENV.id, '7d')
  p.seen.stats = useDeploymentStats(p.host, base, ENV.id, '30d', -180)
  p.seen.facets = useLogFacets(p.host, base, ENV.id, { level: 'error', worker: 'http', q: '' })
  p.seen.diff = useConfigDiff(p.host, base, ENV.id, 12, 10)
  p.seen.nodiff = useConfigDiff(p.host, base, ENV.id, null)
  p.seen.upload = usePlan(p.host, base, ENV.id, { upload: 'up-1', commit: 'ignored' })
  p.seen.commit = usePlan(p.host, base, ENV.id, { commit: heldCommit })
  p.seen.head = usePlan(p.host, base, null)
  return null
}

describe('the reads', () => {
  it('ask each route with its period, filters and query, and read nothing without an environment', async () => {
    const h = fakeHost(base, cloudAnswers(cloudData()))
    const seen: Record<string, unknown> = {}
    await act(async () => root.render(<Reads host={h.host} seen={seen} />))
    await flush()
    const asked = reads(h).map((p) => [p.path, p.query ?? null])
    expect(asked).toEqual(
      expect.arrayContaining([
        [`/teams/${TEAM.id}/projects/summary`, { period: '1h', deployments_since: '2026-12-14T03:00:00.000Z' }],
        [apiPath('/traffic'), { period: '7d' }],
        [apiPath('/deployments/stats'), { period: '30d', utc_offset: '-180' }],
        [apiPath('/logs/facets'), { level: 'error', worker: 'http' }],
        [apiPath('/config/versions/12/diff'), { against: '10' }],
        [apiPath('/plan'), { upload: 'up-1' }],
        [apiPath('/plan'), { commit: heldCommit }],
      ]),
    )
    // No environment, no version: nothing asked.
    expect(asked).toHaveLength(7)
    expect((seen.summary as { data: { period: string } }).data.period).toBe('24h')
    expect((seen.upload as { data: { fingerprint: string } }).data.fingerprint).toBe(held.fingerprint)
  })
})

describe('the machines', () => {
  it('restart the engine or a group, stop and start: a POST with no body, the group name encoded', async () => {
    const h = fakeHost(base, accepted())
    await restartEngine(h.host, base, ENV.id)
    await restartGroup(h.host, base, ENV.id, 'app')
    await restartGroup(h.host, base, ENV.id, 'a b/c')
    await stopEnvironment(h.host, base, ENV.id)
    await startEnvironment(h.host, base, ENV.id, 'k1')
    const w = writes(h)
    expect(w.map((x) => [x.method, x.path])).toEqual([
      ['POST', apiPath('/machines/engine/restart')],
      ['POST', apiPath('/machines/groups/app/restart')],
      ['POST', apiPath('/machines/groups/a%20b%2Fc/restart')],
      ['POST', apiPath('/machines/stop')],
      ['POST', apiPath('/machines/start')],
    ])
    expect(w.every((x) => !('body' in x))).toBe(true)
    expect(w[4].idempotency_key).toBe('k1')
  })
})

describe('the config', () => {
  it('saves a draft by worker and key, applies and restores against the version read', async () => {
    const h = fakeHost(base, accepted())
    await saveConfigDraft(h.host, base, ENV.id, { queue: { 'adapter.config.max_attempts': 5, retry: null } })
    await applyConfig(h.host, base, ENV.id, 12)
    await restoreConfigVersion(h.host, base, ENV.id, 3, 13)
    expect(writes(h).map((x) => [x.method, x.path, x.body])).toEqual([
      ['PATCH', apiPath('/config/draft'), { workers: { queue: { 'adapter.config.max_attempts': 5, retry: null } } }],
      ['POST', apiPath('/config/apply'), { expected_version: 12 }],
      ['POST', apiPath('/config/versions/3/restore'), { expected_version: 13 }],
    ])
  })
})

describe('the domains', () => {
  it('adds a trimmed lower-case hostname, checks and removes by id', async () => {
    const h = fakeHost(base, accepted())
    await addDomain(h.host, base, ENV.id, '  Api.Acme.com ')
    await checkDomain(h.host, base, ENV.id, 'dom-1')
    await removeDomain(h.host, base, ENV.id, 'dom-1')
    expect(writes(h).map((x) => [x.method, x.path, x.body])).toEqual([
      ['POST', apiPath('/domains'), { hostname: 'api.acme.com' }],
      ['POST', apiPath('/domains/dom-1/check'), undefined],
      ['DELETE', apiPath('/domains/dom-1'), undefined],
    ])
  })
})

describe('the resources', () => {
  it('rotate, bind, detach and add a schema', async () => {
    const h = fakeHost(base, accepted())
    await rotateCredentials(h.host, base, ENV.id, 'res-db')
    await rotateCredentials(h.host, base, ENV.id, 'res-db', {
      credential_id: 'c1',
      force: true,
      confirm_impact: true,
      affected_deployment_ids: ['d1'],
    })
    await bindResource(h.host, base, ENV.id, 'res-db', 'archive')
    await bindResource(h.host, base, ENV.id, 'res-db', 'archive', 'c1')
    await detachResource(h.host, base, ENV.id, 'res-db', 'archive')
    await addSchema(h.host, base, ENV.id, 'audit', 'primary')
    expect(writes(h).map((x) => [x.path, x.body])).toEqual([
      [apiPath('/resources/res-db/rotate-credentials'), undefined],
      [
        apiPath('/resources/res-db/rotate-credentials'),
        { credential_id: 'c1', force: true, confirm_impact: true, affected_deployment_ids: ['d1'] },
      ],
      [apiPath('/resources/res-db/bind'), { alias: 'archive' }],
      [apiPath('/resources/res-db/bind'), { alias: 'archive', credential_id: 'c1' }],
      [apiPath('/resources/res-db/detach'), { alias: 'archive' }],
      [apiPath('/resources'), { kind: 'database', alias: 'audit', placement: 'schema', anchor: 'primary' }],
    ])
  })
})

describe('the plan', () => {
  it('use existing, Postgres layout and tier', async () => {
    const h = fakeHost(base, accepted())
    await setUseExisting(h.host, base, ENV.id, 'database', 'analytics', true)
    await setPostgresLayout(h.host, base, ENV.id, [{ alias: 'audit', placement: 'schema', anchor: 'analytics' }])
    await setPostgresTier(h.host, base, ENV.id, 'analytics', 'dedicated')
    expect(writes(h).map((x) => [x.path, x.body])).toEqual([
      [apiPath('/plan/use-existing'), { kind: 'database', alias: 'analytics', existing: true }],
      [apiPath('/plan/postgres-layout'), { aliases: [{ alias: 'audit', placement: 'schema', anchor: 'analytics' }] }],
      [apiPath('/plan/postgres-tier'), { alias: 'analytics', tier: 'dedicated' }],
    ])
  })
})

describe('the deployment of a held plan', () => {
  it('approves what the plan lists: new resources and overrides, with its fingerprint as If-Match', () => {
    expect(approvalOf(held)).toEqual({
      resources: true,
      overrides: true,
      fingerprint: held.fingerprint,
      commit: heldCommit,
    })
    const plain = { ...held, plan: { ...held.plan, overrides: undefined, resources: held.plan.resources.slice(1) } }
    expect(approvalOf(plain)).toMatchObject({ resources: false, overrides: false })
  })

  it('sends the plan commit, or the upload with its CI run and no commit; If-Match only when something is approved', () => {
    const a = approvalOf(held)
    expect(deploymentRequest(a)).toEqual({
      body: { confirm_resources: true, confirm_overrides: true, commit: heldCommit },
      ifMatch: held.fingerprint,
    })
    expect(deploymentRequest(a, { commit: 'abc1234' }).body).toMatchObject({ commit: 'abc1234' })
    const ci = { provider: 'github_actions' as const, run_id: '42' }
    expect(deploymentRequest(a, { upload: 'up-1', ci })).toEqual({
      body: { confirm_resources: true, confirm_overrides: true, upload: 'up-1', ci },
      ifMatch: held.fingerprint,
    })
    expect(deploymentRequest({ resources: false, overrides: false, fingerprint: 'f', commit: 'c' })).toEqual({
      body: { confirm_resources: false, confirm_overrides: false, commit: 'c' },
      ifMatch: undefined,
    })
  })

  it('creates it through the write route with `if_match`', async () => {
    const h = fakeHost(base, accepted())
    await createDeployment(h.host, base, ENV.id, approvalOf(held), {}, 'dep-key')
    expect(writes(h)).toEqual([
      {
        method: 'POST',
        path: apiPath('/deployments'),
        body: { confirm_resources: true, confirm_overrides: true, commit: heldCommit },
        idempotency_key: 'dep-key',
        if_match: held.fingerprint,
      },
    ])
  })
})
