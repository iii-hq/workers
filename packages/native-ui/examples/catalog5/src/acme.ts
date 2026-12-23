/**
 * The demo data of the example: the jobs and the stored values of Acme, a
 * company that does not exist. Everything is worked out from one `now`, in
 * UTC, so a host that fixes its clock draws the same picture every time.
 */
import type { FlowLink, FlowNode, HeatCell, Hue, JsonValue, TimelineTrack, TreemapItem } from '@iii-dev/native-ui'

export const SECOND = 1000
export const MIN = 60 * SECOND
export const HOUR = 60 * MIN
export const DAY = 24 * HOUR

/** The zone of every schedule here: its days start at `midnight(now)`, with no zone arithmetic in the script. */
export const ZONE = 'UTC'
export const midnight = (now: number) => now - (now % DAY)
/** The next time it is `at` ms past midnight, today or tomorrow. */
export const next = (now: number, at: number) => midnight(now) + at + (midnight(now) + at > now ? 0 : DAY)

/** 0..1, the same for the same `i`. */
export const noise = (i: number) => {
  const x = Math.sin(i * 12.9898) * 43758.5453
  return x - Math.floor(x)
}
export const pick = <T>(list: readonly T[], i: number): T => list[Math.floor(noise(i) * list.length)]

export interface Job {
  id: string
  title: string
  when: string
  hue: Hue
  /** Minutes from midnight of each run of a day. */
  minutes: number[]
  seconds: number
}

const hours = (...list: number[]) => list.map((h) => h * 60)

export const JOBS: Job[] = [
  {
    id: 'clean-sessions',
    title: 'Clean old sessions',
    when: 'every 3 hours',
    hue: 'purple',
    minutes: hours(0, 3, 6, 9, 12, 15, 18, 21),
    seconds: 95,
  },
  {
    id: 'nightly-report',
    title: 'Nightly report',
    when: 'every day at 02:00',
    hue: 'teal',
    minutes: hours(2),
    seconds: 2400,
  },
  {
    id: 'invoices',
    title: 'Send the invoices',
    when: 'every day at 08:00',
    hue: 'amber',
    minutes: hours(8),
    seconds: 340,
  },
  {
    id: 'backup-postgres',
    title: 'Back up Postgres',
    when: 'every day at 15:00',
    hue: 'green',
    minutes: hours(15),
    seconds: 1260,
  },
]

/** The lanes of `days` days from `from`: what ran and what will, one too frequent to draw, one with nothing in view. */
export function lanes(now: number, from: number, days: number): TimelineTrack[] {
  const starts = (job: Job) =>
    Array.from({ length: days }, (_, d) => job.minutes.map((m) => from + d * DAY + m * MIN)).flat()
  return [
    {
      id: 'sync-inventory',
      label: 'Sync inventory',
      detail: 'every 5 minutes',
      hue: 'blue',
      band: { every: 5 * MIN },
      marks: [
        { id: 'sync-a', at: now - 5 * HOUR - 16 * MIN, for: 12 * SECOND, state: 'failed' },
        { id: 'sync-b', at: now - 2 * HOUR - 41 * MIN, for: 9 * SECOND, state: 'failed' },
      ],
    },
    ...JOBS.map((job) => ({
      id: job.id,
      label: job.title,
      detail: job.when,
      hue: job.hue,
      marks: starts(job).map((at, i) => ({
        id: `${job.id}-${i}`,
        at,
        for: job.seconds * SECOND,
        state: job.id === 'clean-sessions' && i === 2 ? ('missed' as const) : ('ok' as const),
      })),
    })),
    {
      id: 'reindex',
      label: 'Reindex the search',
      detail: 'started by hand',
      marks: [{ id: 'reindex-now', at: now - 38 * MIN, state: 'running' }],
    },
    {
      id: 'payouts',
      label: "Reconcile the marketplace's payouts with the bank statement of the previous month",
      detail: 'on the 1st, at 06:00',
      hue: 'rose',
      marks: [],
      note: 'Next on the 1st',
    },
  ]
}

/** Seven days by 24 hours: a dot per job that starts in the hour, the hours with two in warning, the gone ones faint. */
export function week(now: number): HeatCell[] {
  const gone = (now - midnight(now)) / HOUR
  const names = weekRows(now)
  const cells: HeatCell[] = []
  for (let r = 0; r < 7; r++) {
    for (let c = 0; c < 24; c++) {
      const dots = JOBS.filter((job) => job.minutes.includes(c * 60)).map((job) => job.hue)
      // Tomorrow the report starts an hour later, with the sessions.
      if (r === 1 && c === 3) dots.push('teal')
      const dim = r === 0 && c + 1 <= gone
      if (!dots.length && !dim) continue
      cells.push({
        r,
        c,
        dots,
        dim,
        tone: dots.length > 1 ? 'warning' : undefined,
        label: `${names[r]} ${hour(c)}, ${dots.length === 1 ? '1 schedule' : `${dots.length} schedules`}`,
      })
    }
  }
  return cells
}
const DAY_NAMES = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const weekDays = (now: number) => Array.from({ length: 7 }, (_, i) => new Date(midnight(now) + i * DAY))
/** Today, Tomorrow, then the days by name. */
export const weekRows = (now: number) =>
  weekDays(now).map((d, i) => ['Today', 'Tomorrow'][i] ?? DAY_NAMES[d.getUTCDay()])
/** 18 Dec, 19 Dec, … */
export const weekDetails = (now: number) => weekDays(now).map((d) => `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`)
export const hour = (h: number) => `${String(h).padStart(2, '0')}:00`
export const clock = (minute: number) =>
  `${hour(Math.floor(minute / 60)).slice(0, 3)}${String(minute % 60).padStart(2, '0')}`

/** The last 24 runs of a job, in seconds, one of them failed and some slower than usual. */
export const RUN_SECONDS = Array.from({ length: 24 }, (_, i) =>
  i === 17 ? 12.4 : Number((i >= 12 && i < 17 ? 3.2 + (i - 12) * 0.9 : 2.1 + noise(i) * 0.5).toFixed(1)),
)
export const runTone = (i: number) => (i === 17 ? 'danger' : i >= 12 && i < 17 ? 'warning' : null)

// ── State ───────────────────────────────────────────────────────────────────

export const STATUSES = ['paid', 'shipped', 'pending', 'refunded'] as const
export const STATUS_HUES: Record<string, Hue> = { paid: 'green', shipped: 'blue', pending: 'amber', refunded: 'rose' }
const NAMES = ['Ana Lima', 'Bruno Reis', 'Chen Wei', 'Dana Cole', 'Emre Kaya', 'Fatou Diop']
const CITIES = ['Recife', 'Porto', 'Taipei', 'Austin', 'Izmir', 'Dakar']

export interface Order {
  key: string
  status: string
  total: number
  gift: boolean
  paid_at: number | null
  updated_at: number
  customer: { name: string; city: string; email: string; since: number }
  items: { sku: string; qty: number }[]
  note: string | null
}

export function order(i: number, now: number): Order {
  const status = i % 17 === 5 ? 'refunded' : pick(STATUSES.slice(0, 3), i)
  const who = Math.floor(noise(i + 3) * NAMES.length)
  return {
    key: `order_${1042 - i}`,
    status,
    total: Number((20 + noise(i + 7) * 700).toFixed(2)),
    gift: noise(i + 11) > 0.7,
    paid_at: status === 'pending' ? null : now - i * 11 * MIN - 5 * MIN,
    updated_at: now - i * 11 * MIN,
    customer: {
      name: NAMES[who],
      city: CITIES[who],
      email: `${NAMES[who].split(' ')[0].toLowerCase()}@example.com`,
      since: 2019 + who,
    },
    items: Array.from({ length: 1 + (i % 4) }, (_, n) => ({
      sku: `SKU-${100 + ((i * 7 + n) % 60)}`,
      qty: 1 + (n % 3),
    })),
    note: i % 6 === 0 ? 'Leave it with the neighbour' : null,
  }
}

export const ORDER = (now: number): JsonValue => ({
  status: 'paid',
  total: 189.9,
  gift: true,
  paid_at: now - 14 * SECOND,
  created_at: '2026-12-18T14:21:09.500Z',
  coupon: null,
  customer: { name: 'Ana Lima', city: 'Recife', address: { street: 'Rua do Sol', number: 120, floor: null } },
  items: [
    { sku: 'MUG-01', name: 'Mug, blue', qty: 2, price: 24.95 },
    { sku: 'TEE-07', name: 'T-shirt, M', qty: 1, price: 140 },
  ],
  'tax.rate': 0.17,
  tags: [],
  meta: {},
})

export const SCOPES: TreemapItem[] = [
  { id: 'sessions', label: 'sessions', detail: '1,204 keys, 61 writes/h', value: 420_000, heat: 0.55 },
  { id: 'orders', label: 'orders', detail: '214 keys, 96 writes/h', value: 310_000, heat: 0.9 },
  { id: 'inventory', label: 'inventory', detail: '880 keys', value: 128_000, heat: 0.35 },
  { id: 'harness', label: 'harness', detail: '36 keys', value: 74_000, heat: 0.3 },
  { id: 'cron', label: 'cron', detail: '7 keys', value: 22_000, heat: 0.05 },
  { id: 'flags', label: 'feature-flags', detail: '12 keys', value: 21_000, heat: 1, hue: 'amber' },
  { id: 'archive', label: 'archive', detail: 'empty', value: 0 },
]

export const FLOW_COLUMNS: FlowNode[][] = [
  [
    { id: 'w:checkout', label: 'checkout', detail: '61 writes/h' },
    { id: 'w:payments', label: 'payments', detail: '35 writes/h' },
    { id: 'w:auth', label: 'auth', detail: '40 writes/h' },
  ],
  [
    { id: 's:orders', label: 'orders' },
    { id: 's:sessions', label: 'sessions' },
  ],
  [
    { id: 'l:receipt', label: 'mailer::receipt' },
    { id: 'l:pick', label: 'warehouse::pick' },
    { id: 'l:idle', label: 'audit::on-change', detail: 'nothing in the last hour' },
  ],
]
export const FLOW_LINKS: FlowLink[] = [
  { from: 'w:checkout', to: 's:orders', value: 61, hue: 'blue' },
  { from: 'w:payments', to: 's:orders', value: 35, hue: 'blue' },
  { from: 'w:auth', to: 's:sessions', value: 40 },
  { from: 's:orders', to: 'l:receipt', value: 58, hue: 'teal' },
  { from: 's:orders', to: 'l:pick', value: 38, hue: 'teal' },
]

export const WRITES = Array.from({ length: 24 }, (_, i) => Math.round(2 + noise(i + 20) * 18))
export const DELETES = Array.from({ length: 24 }, (_, i) => (noise(i + 50) > 0.65 ? Math.round(noise(i + 60) * 9) : 0))
export const EXPIRED = Array.from({ length: 24 }, (_, i) => (noise(i + 70) > 0.8 ? 2 : 0))
