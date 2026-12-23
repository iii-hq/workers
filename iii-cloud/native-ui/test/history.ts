/**
 * What the versions of shop and courier were before the boards' afternoon,
 * what each of their files said, and what iii cloud counts of them. Made up.
 */
import { at, type Json, NOW, type Ship } from './world'

type Old = [number, number, number, number, number, string, string, string, 'failed'?]
/** Number, day, hour, minute, how long it took in seconds, who, commit, what. */
const old = (env: string, rows: Old[]): Ship[] =>
  rows.map(([n, day, hour, minute, took, by, sha, message, status]) => ({
    n,
    env,
    asked: at(day, hour, minute),
    took,
    by,
    sha,
    message,
    ...(status
      ? {
          status,
          stage: 1,
          more: {
            error: {
              stage: 'build',
              worker: 'checkout',
              code: 'BUILD_FAILED',
              hint: 'checkout did not build.',
              action: 'Look at its last lines.',
            },
          },
        }
      : {}),
  }))

export const older = (): Ship[] => [
  ...old('shop-prod', [
    [178, -23, 10, 12, 92, 'Leo', 'b10c2d1', 'Sort by price', 'failed'],
    [179, -23, 13, 40, 268, 'Leo', 'b10c2d2', 'Sort by price'],
    [183, -19, 11, 5, 252, 'Mira', 'c20d3e1', 'Warehouse names in the cart'],
    [188, -15, 16, 30, 246, 'Ana', 'd30e4f1', 'Send receipts again'],
    [192, -11, 9, 50, 184, 'Leo', 'e40f501', 'New checkout steps', 'failed'],
    [193, -11, 14, 8, 254, 'Leo', 'e40f502', 'New checkout steps'],
    [197, -9, 10, 44, 237, 'Mira', 'f50a601', 'Smaller pictures'],
    [201, -7, 17, 2, 58, 'Ana', 'a60b701', 'A word in the footer'],
    [204, -4, 12, 20, 249, 'Leo', 'b70c801', 'Search by code'],
  ]),
  ...old('cour-prod', [
    [44, -26, 10, 20, 181, 'Ana', '1a2b3c1', 'Routes on a map'],
    [46, -24, 15, 2, 168, 'Leo', '1a2b3c2', 'Answer from the map'],
    [47, -20, 9, 31, 174, 'Mira', '1a2b3c3', 'Ask for a signature'],
    [49, -17, 11, 45, 66, 'Mira', '1a2b3c4', 'Sign with a finger', 'failed'],
    [50, -17, 12, 30, 179, 'Mira', '1a2b3c5', 'Sign with a finger'],
    [52, -12, 16, 12, 190, 'Ana', '1a2b3c6', 'Tell when it is near'],
    [53, -6, 10, 8, 172, 'Leo', '1a2b3c7', 'Shorter notices'],
    [54, -3, 14, 51, 175, 'Ana', '1a2b3c8', 'Phone the courier'],
  ]),
]

// ── Stages ──────────────────────────────────────────────────────────────────

export const STAGES = ['validation', 'build', 'resources', 'config_secrets', 'workers', 'routes_tls']
/** What each stage takes of a version that takes 236 seconds, as the board has it. */
const SHARE = [5, 106, 11, 6, 91, 17]
/** When each began and ended, in ms from the start. */
export function clockOf(took: number | null): [number, number][] {
  const whole = SHARE.reduce((a, b) => a + b, 0)
  let t = 0
  return SHARE.map((s) => {
    const from = t
    t += (s * 1000 * (took ?? whole)) / whole
    return [Math.round(from), Math.round(t)]
  })
}

// ── What changed ────────────────────────────────────────────────────────────

const FORM = (street: string): string =>
  [
    ...Array.from({ length: 33 }, (_, i) => `// ${i + 1}`),
    'export function AddressForm({ place, save }: Props) {',
    '  const [number, setNumber] = useState(place.number)',
    '',
    '  // The form follows the envelope.',
    '  return (',
    '    <form onSubmit={save}>',
    '      <Postcode onFound={setPlace} />',
    street,
    '      <Number value={number} onChange={setNumber} />',
    '      <Next />',
    '    </form>',
    '  )',
    '}',
  ].join('\n')
const HISTORY = (keep: string[]): string =>
  ["import type { Route } from './route'", '', 'const routes = new Map<string, Route>()', ...keep, ''].join('\n')

/** The text of a file by the versions that have it; the last one before a version is its own. */
const FILES: Record<string, Record<string, Record<number, string>>> = {
  'shop-prod': {
    'site/src/address.tsx': {
      178: FORM('      <Address value={place.address} onChange={setAddress} />'),
      209: FORM('      <StreetFields street={place.street} />'),
      212: FORM('      <StreetFields street={place.street} city={place.city} />'),
    },
    'checkout/address.ts': {
      178: 'export type Place = { address: string }',
      209: 'export type Place = { street: string; city: string }',
    },
    'inventory/warehouse.ts': { 178: 'export const TRIES = 1', 214: 'export const TRIES = 5\nexport const WAIT = 250' },
  },
  'cour-prod': {
    'tracker/src/history.ts': {
      44: HISTORY(['export const add = (route: Route) => save(route)']),
      57: HISTORY(['export function add(route: Route) {', '  routes.set(route.id, route)', '  save(route)', '}']),
      // #58 is #56 again, and #59 an agent's fix.
      58: HISTORY(['export const add = (route: Route) => save(route)']),
      59: HISTORY([
        'const KEEP = 24 * HOUR',
        'export function add(route: Route) {',
        '  if (age(route) < KEEP) routes.set(route.id, route)',
        '  // older ones are read from the database',
        '  save(route)',
        '}',
      ]),
    },
    'tracker/src/index.ts': {
      44: 'serve(add)',
      57: 'serve(add)\nserve(routes)',
      58: 'serve(add)',
      59: 'serve(add)\nserve(routes)',
    },
    'notify/photo.ts': { 44: 'export const size = 640', 56: 'export const size = 1080' },
    '.env.example': { 44: 'SMTP_URL=', 56: 'SMTP_URL=\nPHOTO_KEY=' },
  },
  'supp-prod': {
    'inbox/src/voice.ts': { 88: 'export const LONGEST = 120\nexport const keep = (note) => save(note)' },
    'inbox/src/index.ts': { 80: 'serve(read)', 88: 'serve(read)\nserve(voice)' },
    'replies/src/index.ts': { 80: 'answer(text)', 88: 'answer(text ?? heard)' },
  },
}
const textAt = (env: string, path: string, n: number): string | null => {
  const versions = Object.entries(FILES[env]?.[path] ?? {}).filter(([v]) => Number(v) <= n)
  return versions.length ? versions[versions.length - 1][1] : null
}
const isSecret = (path: string) => /\.env/.test(path)

/** The deployment behind an id of these tests: `dep-<environment>-<number>`. */
const numberOf = (id: unknown): number => Number(String(id).split('-').pop())

/** `iii-cloud::version::changes`. */
export function changesOf(env: string, all: readonly Json[], fromId: unknown, toId: unknown): Json {
  const ref = (id: unknown) => {
    const d = all.find((x) => x.id === id)
    return { commit: String((d?.commit as Json)?.sha), deployment_id: String(id), number: numberOf(id) }
  }
  const [a, b] = [numberOf(fromId), numberOf(toId)]
  const between = (low: number, high: number) =>
    all
      .filter((d) => Number(d.number) > low && Number(d.number) <= high && d.status === 'ready')
      .sort((x, y) => Number(y.number) - Number(x.number))
      .map((d) => ({
        sha: String((d.commit as Json).sha),
        message: String((d.commit as Json).message).split('\n')[0],
        author: 'Leo',
        at: d.created_at,
      }))
  return {
    commits: b > a ? between(a, b) : [],
    undone: a > b ? between(b, a) : [],
    files: Object.keys(FILES[env] ?? {}).flatMap((path) => {
      const [x, y] = [textAt(env, path, a), textAt(env, path, b)]
      if (x === y) return []
      const lines = (t: string | null) => (t === null ? [] : t.split('\n'))
      return {
        path,
        status: x === null ? 'added' : y === null ? 'removed' : 'changed',
        added: lines(y).filter((l) => !lines(x).includes(l)).length,
        removed: lines(x).filter((l) => !lines(y).includes(l)).length,
        secret: isSecret(path),
        workers: [path.split('/')[0]],
      }
    }),
    compose:
      env === 'cour-prod' && a < 57 !== b < 57
        ? {
            path: 'worker-compose.yaml',
            changes: [
              {
                container: 'http',
                key: 'containers.http.config.timeout_ms',
                before: '5000',
                after: '8000',
                hidden: false,
              },
            ].map((c) => (b < a ? { ...c, before: c.after, after: c.before } : c)),
          }
        : null,
    cut: false,
    from: ref(fromId),
    to: ref(toId),
    read_from: 'folder',
  }
}

/** `iii-cloud::version::file`. */
export function fileOf(env: string, path: string, fromId: unknown, toId: unknown): Json {
  const side = (id: unknown): Json => {
    if (isSecret(path)) return { state: 'secret', text: null, cut: false, hidden: 0 }
    const text = textAt(env, path, numberOf(id))
    return text === null
      ? { state: 'absent', text: null, cut: false, hidden: 0 }
      : { state: 'text', text, cut: false, hidden: 0 }
  }
  return { path, from_path: null, from: side(fromId), to: side(toId) }
}

// ── What was said on the way up ─────────────────────────────────────────────

/** The log of a version's making, oldest first: seconds from its start, who, how loud, what. */
const SAID: Record<string, [number, string | null, string, string][]> = {
  'dep-shop-prod-209': [
    [6, null, 'info', 'api, checkout, inventory, mailer built'],
    [27, 'site', 'info', 'vite, building for production'],
    [34, 'site', 'info', '187 modules'],
    [37, 'site', 'error', "src/address.tsx:41:6 TS2741: Property 'city' is missing, StreetFields asks for it"],
    [38, 'site', 'error', 'site left, exit code 1'],
  ],
  'dep-shop-prod-214': [
    [5, null, 'info', 'The plan passed the check'],
    [111, null, 'info', '5 images built'],
    [128, 'site', 'info', 'site is ready'],
    [142, 'checkout', 'info', 'checkout is ready'],
    [151, 'api', 'info', 'api is ready'],
    [160, 'mailer', 'info', 'signing in to SMTP'],
    [163, 'inventory', 'warn', 'reading the stock takes longer than usual'],
  ],
}
export const saidOf = (d: Json): Json[] =>
  (SAID[String(d.id)] ?? [])
    .map(([s, worker, level, message]) => ({
      time: new Date(Date.parse(String(d.created_at)) + s * 1000).toISOString(),
      source: worker ? 'worker' : 'build',
      worker,
      level,
      message,
    }))
    .filter((l) => Date.parse(l.time) <= NOW)
    .reverse()

// ── What iii cloud counts ───────────────────────────────────────────────────

const middle = (all: number[]): Json | null =>
  all.length
    ? {
        count: all.length,
        median_seconds: [...all].sort((a, b) => a - b)[Math.floor((all.length - 1) / 2)],
        p90_seconds: Math.max(...all),
      }
    : null
export function statsOf(all: readonly Json[]): Json {
  const of = (status: string) => all.filter((d) => d.status === status)
  const seconds = (from: unknown, to: unknown) => (Date.parse(String(to)) - Date.parse(String(from))) / 1000
  const count = (status: string) => of(status).length
  const fixed = of('failed').flatMap((d) => {
    const next = of('ready')
      .filter((x) => Number(x.number) > Number(d.number))
      .sort((a, b) => Number(a.number) - Number(b.number))[0]
    return next ? [seconds(d.finished_at, next.finished_at)] : []
  })
  const counts = Object.fromEntries(
    ['queued', 'in_progress', 'needs_action', 'ready', 'failed', 'replaced', 'canceled'].map((s) => [s, count(s)]),
  )
  return {
    period: '30d',
    utc_offset: 0,
    since: new Date(NOW - 30 * 86_400_000).toISOString(),
    counts,
    days: [],
    summary: {
      counts,
      failed_at: Object.fromEntries(
        STAGES.map((s) => [s, of('failed').filter((d) => (d.error as Json | null)?.stage === s).length]),
      ),
      duration: middle(of('ready').map((d) => seconds(d.started_at, d.finished_at))),
      recovery: middle(fixed),
      last_failure: null,
    },
  }
}

/** What going back to a version brings back, in the words iii cloud uses. */
export const previewOf = (target: Json, all: readonly Json[]): Json => {
  const later = all.filter((d) => Number(d.number) > Number(target.number) && d.status === 'ready')
  return {
    target: { id: target.id, number: target.number, commit: (target.commit as Json).sha },
    returns: ['code', 'worker images', 'config version 8', 'the workers of each machine group'],
    stays: ['data', 'secrets', 'resources created later', 'group sizes', 'the environment’s settings'],
    side_effects: later.length ? [`Migrations run by #${later[0].number} are not reverted.`] : [],
    queue: null,
  }
}
