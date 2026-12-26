/** Three environments of shop, one after the other: what each has that the next one doesn't, and iii cloud's plan of each commit. */
import type { Worker } from './fake'
import { giveInside, type Inside, inside } from './inside'
import { answer, at, deployment, type Json, type World, world } from './world'

type Row = [sha: string, message: string, author: string]
const DEV: Row[] = [
  ['e90b3f7', 'Gift cards, second cut', 'Mira'],
  ['41b0e9d', 'A gift card can be split', 'Mira'],
]
export const WAIT: Row[] = [
  ['b27e0d4', 'Round the totals', 'Mira'],
  ['6b12ef9', 'Wait longer for the carrier', 'Leo'],
  ['77ac215', 'Gift cards, first cut', 'Mira'],
  ['d41c08a', 'Add the gift-cards worker', 'Mira'],
  ['2c90d1f', 'Say why a coupon failed', 'Leo'],
]
const BOTH: Row[] = [
  ['51ad9c0', 'Split the address form', 'Ana'],
  ['aa41c7d', 'Faster product page', 'Leo'],
]
const ONLY: Row = ['8f3c1aa', 'Retry warehouse-api with backoff', 'Ana']

export function rising(): World {
  const w = world()
  w.commits['shop-dev'] = [...DEV, ...WAIT, ...BOTH]
  w.commits['shop-stg'] = [...WAIT, ...BOTH]
  w.commits['shop-prod'] = [ONLY, ...BOTH]
  const all = w.deployments['shop-prod'].filter((d) => d.number !== 214).map((d) => ({ ...d, current: false }))
  w.deployments['shop-prod'] = [
    deployment({
      n: 214,
      env: 'shop-prod',
      asked: at(0, 9, 9),
      took: 212,
      by: 'Ana',
      sha: ONLY[0],
      message: ONLY[1],
      current: true,
    }),
    ...all,
  ]
  return w
}

/** What a commit needs, by how old it is: each has what the ones before it brought. */
const NEEDS = { worker: 'd41c08a', secret: '77ac215', file: '6b12ef9' }
export const MARK = 'f'.repeat(64)
export function planOf(of: Inside, env: string, sha: string, more: Json = {}): Json {
  const all = [...DEV, ...WAIT, ...BOTH].map(([s]) => s)
  const has = (first: string) => all.indexOf(sha) >= 0 && all.indexOf(sha) <= all.indexOf(first)
  const lacks = has(NEEDS.secret) && !of.values[env]?.GIFT_CARD_SIGNING_KEY
  const prod = env.endsWith('prod')
  const file = has(NEEDS.file) && prod
  return {
    plan: {
      settings: { release: { worker: 'api', command: 'pnpm migrate' } },
      variables: has(NEEDS.secret)
        ? [
            {
              name: 'GIFT_CARD_SIGNING_KEY',
              type: 'secret',
              required_by: ['api', 'gift-cards'],
              applies: 'next_deploy',
              status: lacks ? 'missing' : 'set',
            },
          ]
        : [],
      overrides: file
        ? [{ setting: 'healthcheck', console: { path: '/up', timeout: '5s' }, file: { path: '/up', timeout: '10s' } }]
        : [],
      issues: lacks
        ? [
            {
              code: 'SECRET_MISSING',
              severity: 'block',
              location: { file: 'worker-compose.yaml', path: 'containers.api.environment.GIFT_CARD_SIGNING_KEY' },
              message: 'GIFT_CARD_SIGNING_KEY has no value.',
            },
          ]
        : [],
      changes: {
        baseline: true,
        workers: {
          added: has(NEEDS.worker) && prod ? ['gift-cards'] : [],
          changed: [{ name: 'api', fields: ['code'] }],
          removed: [],
        },
        resources: { added: [], removed: [] },
      },
      approval: { required: file, reasons: file ? ['REPLACES_CONSOLE_SETTINGS'] : [] },
      ...more,
    },
    can_deploy: !lacks,
    fingerprint: MARK,
  }
}

/** The worker of that cloud, with the values and the plans. */
export function giveUp<W extends Worker>(
  w: W,
  of: Inside = inside(),
  more: (env: string, sha: string) => Json = () => ({}),
): W {
  giveInside(w, of)
  const before = w.more['iii-cloud::api']
  w.more['iii-cloud::api'] = (p, host) => {
    const plan = /\/environments\/([^/]+)\/plan$/.exec(String(p.path))
    if (!plan?.[1].startsWith('shop') || Object.keys(w.cloud.refused).some((end) => String(p.path).endsWith(end)))
      return before ? before(p, host) : answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as Json)
    const sha = String((p.query as Json).commit)
    return { status: 200, body: planOf(of, plan[1], sha, more(plan[1], sha)) }
  }
  return w
}
