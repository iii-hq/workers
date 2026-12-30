/** The repositories the team's iii cloud sees, and what a new project of one of them becomes. */
import type { Worker } from './fake'
import { MARK } from './up'
import { item, valuesOf } from './values'
import { answer, deployment, iso, type Json, NOW, type World } from './world'

const file = (path: string, workers: string[], more: Json = {}): Json => ({
  path,
  lock: true,
  workers,
  choosable: true,
  issue: null,
  suggested_environment: null,
  ...more,
})
let id = 7000
const repo = (name: string, manifests: Json[], more: Json = {}): Json => ({
  id: ++id,
  full_name: `acme/${name}`,
  default_branch: 'main',
  private: true,
  manifests,
  ...more,
})
const PARTS = ['points', 'rewards', 'http', 'database', 'queue']
/** One that is ready, one that isn't yet, one nothing runs in, and the ones already here: the newest push first. */
export const REPOS: Json[] = [
  repo('loyalty', [file('worker-compose.yaml', PARTS)]),
  repo('warehouse-api', [], { code: { path: 'api', runtime: 'node', start: 'node server.js', web_server: 'fastify' } }),
  repo('brand', []),
  ...['shop', 'courier', 'support', 'docs'].map((n) => repo(n, [file('worker-compose.yaml', ['api', 'http'])])),
]
export const repoNamed = (name: string): Json => REPOS.find((r) => r.full_name === `acme/${name}`) as Json
export { file, repo }

export const HEAD = '5d1e7c2'
export const ENV = 'loyalty-prod'
const SECRETS: Record<string, [string, string]> = {
  LOYALTY_SIGNING_KEY: ['points', 'secret'],
  RESEND_API_KEY: ['rewards', 'secret'],
}

export interface Begun {
  repos: Json[]
  /** Which values were given. */
  given: Set<string>
  /** Which workers said hello. */
  up: Set<string>
  /** More of its plan. */
  plan: Json
  role: string
}
export const begun = (more: Partial<Begun> = {}): Begun => ({
  repos: REPOS,
  given: new Set(),
  up: new Set(),
  plan: {},
  role: 'owner',
  ...more,
})

export const planOfNew = (b: Begun): Json => {
  const lacks = Object.entries(SECRETS).filter(([n]) => !b.given.has(n))
  return {
    plan: {
      environment: 'production',
      settings: { build: null, release: { worker: 'points', command: 'pnpm migrate' }, healthcheck: null },
      workers: PARTS.map((name, i) => ({ name, kind: i < 2 ? 'path' : 'binary', runtime: null, runtime_source: null })),
      groups: [
        { name: 'iii', workers: PARTS.slice(2), size: '0.5x', fixed_reason: null },
        { name: 'app', workers: PARTS.slice(0, 2), size: '0.5x', fixed_reason: null },
      ],
      resources: [
        {
          kind: 'database',
          alias: 'main',
          mode: 'managed',
          action: 'create',
          via: 'database',
          binding: 'DATABASE_URL',
        },
        { kind: 'queue', alias: 'earned', mode: 'managed', action: 'create', via: 'queue', binding: null },
      ],
      variables: Object.entries(SECRETS).map(([name, [by, type]]) => ({
        name,
        type,
        required_by: [by],
        applies: 'next_deploy',
        status: b.given.has(name) ? 'set' : 'missing',
      })),
      overrides: [],
      issues: lacks.map(([name, [by]]) => ({
        code: 'SECRET_MISSING',
        severity: 'block',
        location: { file: 'worker-compose.yaml', path: `containers.${by}.environment.${name}` },
        message: `${name} has no value.`,
      })),
      changes: {
        baseline: false,
        workers: { added: PARTS, changed: [], removed: [] },
        resources: { added: ['database/main', 'queue/earned'], removed: [] },
      },
      ...b.plan,
    },
    can_deploy: !lacks.length,
    fingerprint: MARK,
  }
}

/** The project a create makes, with nothing in it. */
export function put(w: World, env = 'production', production = true): void {
  w.projects.unshift({
    id: 'loyalty',
    name: 'loyalty',
    made: NOW,
    envs: [{ id: ENV, name: env, production, branch: 'main' }],
  } as World['projects'][number])
  w.deployments[ENV] = []
  w.commits[ENV] = [[HEAD, 'Points for every order', 'Mira']]
  w.days[ENV] = []
}
export function sendFirst(w: World, more: Json = {}): Json {
  const d = deployment({
    n: 1,
    env: ENV,
    asked: NOW,
    by: 'Ana',
    sha: HEAD,
    message: 'Points for every order',
    status: 'in_progress',
    stage: 1,
    more,
  })
  w.deployments[ENV].unshift(d)
  return d
}

/** A worker whose iii cloud can make a project of a repository. */
export function giveBegin<W extends Pick<Worker, 'more' | 'cloud'>>(w: W, b: Begun = begun()): W {
  const [read, wrote, values] = ['iii-cloud::api', 'iii-cloud::api::write', 'iii-cloud::values'].map((f) => w.more[f])
  const refused = (path: string) => Object.keys(w.cloud.refused).some((end) => path.endsWith(end))
  w.more['iii-cloud::api'] = (p, host) => {
    const path = String(p.path)
    if (!refused(path)) {
      if (path.endsWith('/github/repositories')) return { status: 200, body: { repositories: b.repos } }
      if (path.endsWith(`/${ENV}/plan`)) return { status: 200, body: planOfNew(b) }
      if (path.endsWith(`/${ENV}/variables`))
        return {
          status: 200,
          body: { variables: [...b.given].map((name) => ({ name, type: 'secret', updated_at: iso(NOW) })) },
        }
      if (path.endsWith(`/${ENV}/health`))
        return {
          status: 200,
          body: {
            status: 'degraded',
            engine: 'ready',
            checked_at: iso(NOW),
            workers: PARTS.map((worker) => ({
              group: 'app',
              worker,
              ready: b.up.has(worker),
              restarts: 0,
              crashloop: false,
            })),
            events: [],
          },
        }
    }
    return read ? read(p, host) : answer(w.cloud, 'GET', path, (p.query ?? {}) as Json)
  }
  w.more['iii-cloud::api::write'] = (p, host) => {
    const path = String(p.path)
    const mine = path.endsWith('/projects') || path.endsWith(`/${ENV}/deployments`)
    if (!mine || refused(path))
      return wrote ? wrote(p, host) : answer(w.cloud, String(p.method), path, {}, p.idempotency_key, p.body)
    const sent = p.body as Json
    w.cloud.writes.push({
      method: String(p.method),
      path,
      key: p.idempotency_key,
      body: { ...sent, if_match: p.if_match },
    })
    if (path.endsWith('/projects')) {
      put(w.cloud, String(sent.environment_name), sent.production === true)
      return { status: 201, body: { project: { id: 'loyalty', name: 'loyalty' }, environment: { id: ENV } } }
    }
    return { status: 202, body: sendFirst(w.cloud) }
  }
  w.more['iii-cloud::values'] = (p, host) => {
    if (p.environment_id !== ENV) return values ? values(p, host) : valuesOf(String(p.environment_id))
    return valuesOf(
      ENV,
      Object.entries(SECRETS).map(([name, [by, type]]) =>
        item(name, null, { type, containers: [by], in_cloud: b.given.has(name) ? 'set' : 'unset' }),
      ),
    )
  }
  const generated = w.more['iii-cloud::secret::generate']
  w.more['iii-cloud::secret::generate'] = (p, host) => {
    if (p.environment_id !== ENV && generated) return generated(p, host)
    b.given.add(String(p.name))
    return { name: p.name, environment_id: p.environment_id }
  }
  const saved = w.more['iii-cloud::values::save']
  w.more['iii-cloud::values::save'] = (p, host) => {
    if (p.environment_id !== ENV && saved) return saved(p, host)
    const items = p.items as Json[]
    for (const i of items) b.given.add(String(i.name))
    return { environment_id: ENV, results: items.map((i) => ({ name: i.name, ok: true, error: null })) }
  }
  return w
}
