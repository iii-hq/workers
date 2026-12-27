/** Acme's shop on Friday 18 December 2026, 14:26 in São Paulo, as the boards tell it. Nothing here is real. */

import { DAY, HOUR, MINUTE } from '../src/model/time'

export type Json = Record<string, unknown>

export const NOW = 1_797_614_760_000
export const SAO_PAULO = 'America/Sao_Paulo'
const OFFSET = 3 * HOUR
/** The midnight that began the 18th. */
const MIDNIGHT = NOW - (14 * 60 + 26) * MINUTE

/** `days` from the 18th, at a time of its clock. */
export const at = (days: number, hour: number, minute = 0, second = 0): number =>
  MIDNIGHT + days * DAY + hour * HOUR + minute * MINUTE + second * 1000

export const clockOf = (now: number) => ({ timezone: SAO_PAULO, now, offsets: [{ from: 0, seconds: -OFFSET / 1000 }] })

const minutes = (days: number, all: readonly number[]) => all.map((m) => at(days, 0, m))
const fill = (n: number, m: number) => Array.from({ length: n }, (_, i) => m + i / 60)

export interface Group {
  row: Json
  /** Every error, oldest first. */
  times: number[]
  message: (i: number) => string
}

const group = (id: string, times: number[], message: (i: number) => string, row: Json): Group => ({
  times,
  message,
  row: {
    id: `grp_${id}`,
    fingerprint: id.padEnd(32, '0'),
    source: 'trace',
    namespace: 'default',
    status: 'new',
    occurrence_count: times.length,
    sessions_affected: 0,
    first_seen_ms: times[0],
    last_seen_ms: times[times.length - 1],
    sparkline: [],
    has_diagnosis: false,
    resolve_until_version_change: false,
    relevant: true,
    ...row,
  },
})

const SKU = [114, 207, 88, 150, 19, 233, 61, 142, 305, 27, 198, 76, 251, 12]
/** The Fridays of warehouse-api: 9, 14, 22 and 41 errors. */
const FRIDAYS = [
  ...minutes(-21, [...fill(3, 675), ...fill(6, 690)]),
  ...minutes(-14, [...fill(4, 660), ...fill(10, 690)]),
  ...minutes(-7, [...fill(3, 645), ...fill(7, 675), ...fill(12, 690)]),
  ...minutes(0, [645, ...fill(4, 660), ...fill(9, 675), ...fill(27, 690)]),
]

export const GROUPS: Record<string, Group> = {
  smtp: group(
    'smtp',
    minutes(0, [791, 799, 806, 821, 835, 842, 849, 856, 862]),
    (i) => `421 too many connections, ${i < 2 ? 11 : 12} open, limit 10`,
    {
      service_name: 'mailer',
      function_id: 'mailer::send',
      title: 'SMTP 421 too many connections',
      first_version: '1.8.0',
      last_version: '1.8.0',
    },
  ),
  wh: group('wh', FRIDAYS, (i) => `no reply in 30.${(i * 3 + 2) % 5} s for KB-${SKU[i % 14]}`, {
    service_name: 'inventory',
    function_id: 'inventory::sync',
    title: 'warehouse-api sent no reply',
    status: 'diagnosed',
    first_version: '2.1.0',
    last_version: '2.3.1',
    has_diagnosis: true,
    regressed_at_ms: at(0, 10, 45),
    resolved_at_ms: at(-4, 16, 20),
    resolved_version: '2.3.0',
  }),
  stock: group(
    'stock',
    minutes(0, [665, 668, 671, 675, 679, 683, 686, 690, 693, 697, 700, 704, 708, 712, 716, 720, 722]),
    (i) => `stock is ${34 + ((i * 7) % 23)} min old, order ${4839 - i}`,
    {
      service_name: 'checkout',
      function_id: 'checkout::place',
      title: 'Stock is too old, order held',
      last_version: '4.2.0',
    },
  ),
  gave: group('gave', minutes(0, [691, 691, 691]), (i) => `gave up on m_8f${21 + i * 3} after 3 tries`, {
    service_name: 'queue',
    function_id: 'queue::consume',
    title: 'inventory.sync gave up after 3 tries',
  }),
  reset: group(
    'reset',
    [-5, -4, -3, -2, -1, 0].map((d) => at(d, 3, 1)),
    () => 'connection reset by peer, after 1 min',
    {
      service_name: 'backup',
      function_id: 'backup::upload',
      title: 'Connection reset by peer',
      first_version: '1.4.0',
      last_version: '1.4.0',
      status: 'diagnosed',
      has_diagnosis: true,
    },
  ),
  addr: group(
    'addr',
    [
      ...Array.from({ length: 38 }, (_, i) => at(-3, 1) + i * 95 * MINUTE),
      ...minutes(0, [32, 141, 265, 402, 498, 560, 611, 655, 702, 744, 790, 851]),
    ],
    () => 'address not found: 550 no such user',
    {
      service_name: 'mailer',
      function_id: 'mailer::send',
      title: 'Address not found',
      status: 'ignored',
      last_version: '1.8.0',
      ignore_rule: { kind: 'occurrences', count: 50 },
      ignore_baseline: { occurrence_count: 7, worker_version: '1.8.0' },
    },
  ),
  card: group(
    'card',
    Array.from({ length: 26 }, (_, i) => at(0, 6, 20 + i * 18 + ((i * 7) % 11))),
    () => 'card declined by the bank',
    {
      service_name: 'checkout',
      function_id: 'checkout::pay',
      title: 'Card declined by the bank',
      status: 'ignored',
      last_version: '4.2.0',
      occurrence_count: 912,
      ignore_rule: { kind: 'occurrences', count: 500 },
      ignore_baseline: { occurrence_count: 700, worker_version: '4.2.0' },
    },
  ),
  coupon: group('coupon', [at(-9, 10), at(0, 14, 2)], () => 'unknown coupon', {
    service_name: 'checkout',
    function_id: 'checkout::coupon',
    title: 'Unknown coupon',
    status: 'ignored',
    last_version: '4.2.0',
    occurrence_count: 1204,
    ignore_rule: { kind: 'forever' },
    ignore_baseline: { occurrence_count: 0 },
  }),
}

/** What the agents found: one that is fairly sure, one that could not tell. */
export const CAUSES: Record<string, Json> = {
  wh: {
    summary:
      'inventory asks warehouse-api for all 40 items at the same moment, once each. On Friday mornings warehouse-api is slow, and most of them run out of time.',
    category: 'bug',
    confidence: 'medium',
    root_cause: {
      description: 'Every request starts at once, and one that fails is never tried again.',
      evidence: [
        {
          kind: 'code',
          path: 'inventory/src/sync.rs',
          line: 86,
          excerpt:
            'let items = stock::stale(&db).await?;\n\njoin_all(items.iter().map(|i| {\n  client.get(i).timeout(S30).send()\n})).await;',
          why: 'It asks for every item at once. Nothing asks a second time.',
        },
        {
          kind: 'trace',
          span_id: 'b'.repeat(16),
          excerpt:
            'inventory::sync   11:30:00\n  GET /stock/KB-114   30.2 s  504\n  GET /stock/KB-207   30.0 s  504\n  … 25 more like these',
          why: '27 of the 40 got no answer in 30 s. The other 13 answered, after 18 s or more.',
        },
        { kind: 'log', excerpt: 'ERROR upstream 504, warehouse-api', why: 'warehouse-api cut it, not us.' },
      ],
    },
    proposed_fix: {
      description: 'Ask for 4 items at a time, and ask again after a wait',
      files: ['inventory/src/sync.rs', 'inventory/src/client.rs'],
      risk: 'low',
      steps: [
        'Put a limit of 4 on join_all',
        'On a 504, ask again after 2 s, then 8 s',
        'Keep the 30 s limit of each one',
      ],
    },
    missing_evidence: ['What warehouse-api did meanwhile. Nobody here can read that log.'],
    related_groups: ['grp_stock', 'grp_gave'],
  },
  reset: {
    summary: 'The storage closes the connection while backup is still sending, and backup does not try again.',
    category: 'unknown',
    confidence: 'low',
    root_cause: {
      description: '',
      evidence: [
        {
          kind: 'trace',
          excerpt: 'PUT /nightly.tar  61 s  reset',
          why: 'The storage closes the connection. backup was still sending.',
        },
        {
          kind: 'code',
          path: 'backup/src/upload.rs',
          line: 57,
          excerpt: 'storage.put(file).await?;',
          why: 'backup doesn’t try again.',
        },
      ],
    },
    proposed_fix: {
      description: 'Write the file’s size in the log, then look again',
      files: [],
      risk: 'low',
      steps: [
        'With it, the agent can tell a big file from a bad connection. Until then, one a night says nothing new.',
      ],
    },
    missing_evidence: [
      'How big the file was: backup doesn’t write it in its log',
      'The storage’s side at 03:00: nobody here can read its log',
    ],
    related_groups: [],
  },
  smtp: {
    summary: 'Three mailers run since 13:08. Each keeps 4 connections open, 12 in all, and the mail server allows 10.',
    category: 'configuration',
    confidence: 'high',
    root_cause: {
      description: '',
      evidence: [
        {
          kind: 'code',
          path: 'mailer/src/smtp.rs',
          line: 31,
          excerpt: 'pool_size: 4,',
          why: 'Each mailer keeps 4 open.',
        },
      ],
    },
    proposed_fix: {
      description: 'Keep 3 connections in each mailer',
      files: ['mailer/src/smtp.rs'],
      risk: 'low',
      steps: [],
    },
    missing_evidence: [],
    related_groups: [],
  },
}

export const look = (id: string, more: Json = {}): Json => ({
  id: `inv_${id}`,
  group_id: `grp_${id}`,
  occurrence_id: `occ_${id}_0`,
  session_id: `sentinel-inv-inv_${id}`,
  mode: 'assisted',
  model: 'm-1',
  repository_id: 'acme/shop',
  checkout_ref: 'git:7f3c2e1d9a',
  status: 'completed',
  created_ms: at(0, 11, 48),
  finished_ms: at(0, 11, 52),
  duration_ms: 4 * MINUTE,
  ...more,
})

export const STATUS: Json = {
  enabled: true,
  engine: { trace_store: 'memory', logs: true },
  sources: { trace: true, log: true },
  ingest: {
    processed_total: 412,
    redactions: 9,
    lost_before_capture: 0,
    tick_backlog_dropped: 0,
    dropped_failed: 0,
    lost_total: 0,
    queued: 0,
    tick_backlog: 0,
    // It has been up for longer than it keeps the hours.
    reading_since_ms: at(-40, 9),
  },
  groups: { open: 5, regressed: 1, ignored: 3, resolved: 0 },
  investigations: { running: 0, open_sessions: 0 },
  repositories: [
    {
      id: 'acme/shop',
      path: '/srv/acme/shop',
      exists: true,
      workers: ['inventory', 'checkout', 'billing', 'mailer', 'backup'],
    },
    { id: 'acme/queue-rules', path: '/srv/acme/queue-rules', exists: false, workers: ['queue'] },
  ],
  ignore_services: [],
}
