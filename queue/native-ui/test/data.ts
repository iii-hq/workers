/** Acme's queues on Friday 18 December 2026 at 14:26:48, in São Paulo: the world of the boards. */

export const HOUR = 3_600_000
export const MINUTE = 60_000
/** São Paulo is three hours behind UTC all year. */
const OFFSET = 3 * HOUR
const DAY0 = Date.UTC(2026, 11, 18) + OFFSET
export const at = (h: number, m = 0, s = 0): number => DAY0 + h * HOUR + m * MINUTE + s * 1000
export const NOW = at(14, 26, 48)
export const VISIT = at(12, 38)
export const CLOCK = { timezone: 'America/Sao_Paulo', now: NOW, offsets: [{ from: 0, seconds: -10_800 }] }

const WHO =
  'lia@moreira otto@braga rui@tavares caio@lemos bia@franco davi@rocha noa@pires compras@casa-lume iara@duarte teo@alves mel@castro gil@nunes eva@campos ravi@melo zoe@teles ion@rezende nina@prates igor@bastos cora@vidal hugo@neri lara@sena enzo@paiva alma@brito joel@moura vera@lins tito@rangel duda@viana ciro@aguiar maia@torres yuri@falcao leda@simas raul@teixeira inga@borges saul@amaral dora@chaves nilo@siqueira rita@macedo alan@furtado gaia@pessoa beto@quintela selma@dutra'.split(
    ' ',
  )
const KIND = 'rrsrprrrsrrsprsrrrsrprsrrsrprsrrsrprsrrpr'
const NAMES: Record<string, string> = { r: 'receipt', s: 'shipped', p: 'password-reset' }
const TOTALS = [189.9, 64.5, 312, 98, 156.7, 720, 133.2, 88.4, 205, 119.9]
export const BUSY = '421 4.7.0 too many connections, try again later'
export const REFUSED = '553 5.1.3 the recipient address is not valid'
const EMAILS = { function_id: 'mailer::send', max_retries: 4, backoff_ms: 10_000 }

type Json = Record<string, unknown>

/** The tries of a message sent at `sent`: `n` of them, `wait` before the second, doubling. */
export const tries = (sent: number, n: number, wait: number, error: string): Json[] => {
  let when = sent + 40
  return Array.from({ length: n }, (_, i) => {
    if (i) when += wait * 2 ** (i - 1) + 200
    return { at: when, took_ms: 180 + i * 7, error }
  })
}

export const LETTERS: Json[] = WHO.map((who, i) => {
  const k = KIND[i]
  const odd = who === 'compras@casa-lume'
  const sent = at(13, 11, 4) + Math.round(i * 45.2 + ((i * 37) % 29)) * 1000
  const order = odd ? 4790 : 4776 + i * 2 + (i % 2)
  const data: Json = {
    to: odd ? who : `${who}.example`,
    template: NAMES[k],
    order: k === 'p' ? null : order,
    total: k === 'r' ? (odd ? 1240 : TOTALS[i % 10]) : null,
    locale: 'pt-BR',
  }
  if (k === 'p') data.expires_at = new Date(sent + 30 * MINUTE).toISOString()
  else
    data.items = odd
      ? [
          { sku: 'LUM-20', quantity: 4 },
          { sku: 'LUM-31', quantity: 1 },
        ]
      : [{ sku: 'LUM-07', quantity: 1 }]
  const all = tries(sent, 5, 10_000, odd ? REFUSED : BUSY)
  const last = all[all.length - 1] as { at: number; took_ms: number }
  return {
    id: `m-${(0x8f21c0 + i * 7919).toString(16)}`,
    payload: {
      ...EMAILS,
      message_id: `m-${i}`,
      traceparent: `00-${(0xabc0 + i).toString(16).padStart(32, '7')}-00f067aa0ba902b7-01`,
      data,
    },
    error: odd ? REFUSED : BUSY,
    failed_at: last.at + last.took_ms,
    retries: 5,
    size_bytes: 180,
    sent_at: sent,
    tries: all,
  }
})
export const ODD = LETTERS[7].id as string

export const STOCK: Json[] = ['guarulhos', 'campinas', 'recife'].map((warehouse, i) => {
  const sent = at(11, 30, 2) + i * 3
  const all = tries(sent, 3, 1000, 'warehouse-api sent no reply')
  const last = all[2] as { at: number; took_ms: number }
  return {
    id: `s-${i + 1}`,
    payload: { warehouse, since: new Date(at(11, 15)).toISOString(), full: false },
    error: 'warehouse-api sent no reply',
    failed_at: last.at + last.took_ms,
    retries: 3,
    size_bytes: 90,
    sent_at: sent,
    tries: all,
  }
})

/** As a worker from before the tries were kept says it. */
export const old = (letter: Json): Json => {
  const { sent_at: sent, tries: _, ...rest } = letter
  return { ...rest, error: 'function call failed', failed_at: sent, sent_at: sent }
}

const OUT = [6, 6, 5, 7, 6, 6, 7, 5, 6, 6, 6, 7, 6, 5, 6, 6, 7, 6, 5, 6, 6, 7, 6, 6, 5, 6, 7, 6, 6, 6]
const IN = [2, 1, 3, 0, 2, 1, 1, 4, 1, 0, 2, 1, 2, 1, 0, 3, 1, 2, 0, 1, 2, 1, 4, 0, 1, 2, 1, 1, 2, 1]
const even = (n: number, phase = 0) => {
  const p = n / 6
  return Array.from({ length: 30 }, (_, i) => {
    const r = (i * 7 + phase) % 6
    return p >= 1 ? Math.round(p + (r - 2.5) / 2.6) : r < p * 6 ? 1 : 0
  })
}
const recent = (arrived: number[], done: number[]) => ({
  until: NOW - 2000,
  every_ms: 10_000,
  arrived,
  done,
  gave_up: done.map(() => 0),
})
/** Five minutes in which nothing came and nothing was done. */
export const STILL = () => recent(even(0), even(0))
const quietButOne = Array.from({ length: 30 }, (_, i) => (i === 12 ? 1 : 0))

export const RULES: Json = {
  max_retries: 4,
  concurrency: 5,
  timeout_ms: 1_800_000,
  type: 'standard',
  backoff_ms: 10_000,
  poll_interval_ms: 100,
  redeliver_on_engine_restart: false,
}

/** Totals at the last visit, and now. */
export const TOTALS_THEN: Record<string, [number, number]> = {
  emails: [51_200, 90],
  'inventory.sync': [8210, 12],
  thumbnails: [120_400, 0],
  'search.index': [80_100, 0],
  'payments.captured': [30_010, 0],
  'orders.created': [30_020, 0],
  'webhooks.out': [15_000, 0],
}
const DONE: Record<string, number> = {
  emails: 2890,
  'inventory.sync': 21,
  thumbnails: 2398,
  'search.index': 1526,
  'payments.captured': 660,
  'orders.created': 654,
  'webhooks.out': 270,
}

export interface QueueRow extends Json {
  name: string
  depth: number | null
  dlq_depth: number | null
  delivered: number | null
  failed: number | null
}

const row = (name: string, depth: number, dead: number, more: Json): QueueRow => ({
  name,
  depth,
  running: depth ? 5 : 0,
  dlq_depth: dead,
  delivered: TOTALS_THEN[name][0] + DONE[name],
  // The three of the stock sync gave up before the last visit.
  failed: TOTALS_THEN[name][1] + (name === 'emails' ? 41 : 0),
  ...more,
})

export const queues = (): QueueRow[] => [
  row('emails', 312, 41, { config: RULES, recent: recent(IN, OUT) }),
  row('inventory.sync', 0, 3, { recent: recent(quietButOne, quietButOne) }),
  row('orders.created', 0, 0, { recent: recent(even(6, 25), even(6, 25)) }),
  row('payments.captured', 0, 0, { recent: recent(even(6, 20), even(6, 20)) }),
  row('search.index', 0, 0, { recent: recent(even(14, 15), even(14, 15)) }),
  row('thumbnails', 0, 0, { recent: recent(even(22, 10), even(22, 10)) }),
  row('webhooks.out', 0, 0, { recent: recent(even(3, 30), even(3, 30)) }),
]

/** Queues where other workers keep the steps of their own work, as the worker tells them. */
export const INSIDE = (): QueueRow[] =>
  (
    [
      ['harness-session-deletion', 'harness', 0, 0],
      ['harness-turn', 'harness', 2, 40],
      ['memory-extraction', 'memory', 0, 0],
    ] as const
  ).map(([name, worker, depth, done]) => ({
    name,
    internal_to: worker,
    depth,
    running: 0,
    dlq_depth: 0,
    delivered: done * 30,
    failed: 0,
    config: worker === 'harness' ? RULES : undefined,
    recent: recent(even(done, 30), even(done, 30)),
  }))

export const LETTERS_OF: Record<string, Json[]> = { emails: LETTERS, 'inventory.sync': STOCK }

/** Where messages are read from: a named queue, whose are in an envelope, and a topic. */
export const NAMED = { rules: {} as never, unheard: false }
export const TOPIC = { rules: null, unheard: false }
