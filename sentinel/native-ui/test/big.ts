/** A shop where everything fails: 300 problems, no two alike, and long texts. As much as the worker answers at once. */
import { type Group, type Json, look, NOW } from './data'
import { type World, world } from './fake'

const DAY = 86_400_000
const HOUR = 3_600_000
const WORDS =
  'the order of the shop did not reach the warehouse because the answer came late and nobody asked again for it'.split(
    ' ',
  )

/** The same numbers in every run. */
function dice(seed: number) {
  let n = seed
  return () => {
    n = (n * 1_103_515_245 + 12_345) & 0x7fffffff
    return n / 0x7fffffff
  }
}

export const prose = (length: number, seed: number): string => {
  const roll = dice(seed + 1)
  let said = `${seed}`
  while (said.length < length) said += ` ${WORDS[Math.floor(roll() * WORDS.length)]}${roll() > 0.93 ? '.' : ''}`
  return said.slice(0, length)
}

/** What a stranger can make an error say: each is hard on something that reads a text. `seed` keeps them apart. */
const strange =
  (piece: (i: number) => string) =>
  (length: number, seed: number): string => {
    let said = `${seed} `
    for (let i = seed; said.length < length; i++) said += piece(i)
    return said.slice(0, length)
  }
export const HOSTILE: Record<string, (length: number, seed: number) => string> = {
  pictures: strange((i) => `![](https://example.com/a/${i}.png)`),
  lines: strange((i) => (i % 3 ? '\n' : `${i % 10}\n`)),
  spaces: strange((i) => (i % 997 ? ' ' : `${i}`)),
  brackets: strange((i) => '[({<"\\`$'[i % 9]),
  sentences: strange((i) => `${i % 10}. `),
  oneWord: strange((i) => 'abcdefghijklmnop'[i % 16]),
  emoji: strange((i) => (i % 2 ? '👩‍👩‍👧‍👦' : 'שלום\u202e')),
  json: strange((i) => `{"k${i}":[{"a":`),
}

const STATES = ['new', 'new', 'diagnosed', 'regressed', 'new', 'diagnosed'] as const

/** `many` problems: two of three open, the others silenced or closed. */
export function big(many = 300, letters = 20_000, text = prose): World {
  const groups: Record<string, Group> = {}
  const causes: Record<string, Json> = {}
  const looks: Json[] = []
  for (let i = 0; i < many; i++) {
    const id = `b${i}`
    const roll = dice(i)
    // Some of the last day, some of every day of the month.
    // One that came three thousand times: as many moments as an answer has.
    const flood = i === 0 ? Array.from({ length: 2_960 }, () => NOW - 30 * DAY * roll()) : []
    const times = [
      ...flood,
      ...Array.from({ length: 14 }, () => NOW - 30 * DAY * roll()),
      ...Array.from({ length: 10 }, () => NOW - DAY * roll()),
      ...(i % 7 ? [] : [NOW - 90_000, NOW - 60_000, NOW - 30_000]),
    ].sort((a, b) => a - b)
    const status = !i ? 'regressed' : i % 3 === 2 ? (i % 2 ? 'ignored' : 'resolved') : STATES[i % STATES.length]
    const said = text(letters, i)
    const found = i % 3 === 0
    groups[id] = {
      times,
      message: () => said,
      row: {
        id: `grp_${id}`,
        status,
        title: text(190, i),
        service_name: `worker-${i % 70}`,
        function_id: `worker-${i % 70}::do::${i}`,
        occurrence_count: times.length,
        first_seen_ms: times[0],
        last_seen_ms: times[times.length - 1],
        first_version: '1.0.0',
        last_version: `1.${i}.0`,
        relevant: i % 11 !== 5,
        has_diagnosis: found,
        resolve_until_version_change: false,
        ...(status === 'regressed' ? { regressed_at_ms: NOW - HOUR * (i % 20), resolved_at_ms: NOW - 3 * DAY } : {}),
        ...(status === 'resolved' ? { resolved_at_ms: NOW - HOUR * (i % 40), resolved_version: '1.0.0' } : {}),
        ...(status === 'ignored'
          ? { ignore_rule: { kind: 'occurrences', count: 50 }, ignore_baseline: { occurrence_count: 3 } }
          : {}),
      },
    }
    if (found) {
      causes[id] = {
        summary: text(400, i),
        category: i % 2 ? 'unknown' : 'bug',
        confidence: 'medium',
        root_cause: {
          description: text(letters, i + 1),
          evidence: Array.from({ length: 12 }, (_, k) => ({
            kind: k % 2 ? 'log' : 'code',
            path: `src/file${k}.rs`,
            line: k + 1,
            excerpt: text(letters / 10, i + k),
            why: text(300, i + k + 7),
          })),
        },
        proposed_fix: {
          description: text(300, i),
          files: ['a.rs'],
          risk: 'low',
          steps: [text(200, i), text(200, i + 3)],
        },
        missing_evidence: [text(120, i)],
        related_groups: [1, 4, 7].map((k) => `grp_b${i + k}`),
      }
    }
    looks.push(look(id, { created_ms: NOW - HOUR * i, finished_ms: NOW - HOUR * i + 60_000 }))
  }
  return world({ groups, causes, looks: looks.slice(0, 100), moves: {} })
}

/** The most the worker keeps of one error: a megabyte of calls, fields and log. */
export function heavy(at = NOW, text = prose): Json {
  const span = (i: number): Json => ({
    span_id: String(i).padStart(16, '0'),
    ...(i ? { parent_span_id: String(i - 1).padStart(16, '0') } : {}),
    name: `execute step::${i}`,
    service_name: `worker-${i % 9}`,
    start_time_unix_nano: (at - 1000 + i) * 1e6,
    end_time_unix_nano: at * 1e6,
    status: i === 149 ? 'error' : 'ok',
    status_description: i === 149 ? text(4_000, i) : undefined,
    attributes: Object.fromEntries(
      Array.from({ length: i === 149 ? 60 : 3 }, (_, k) => [`${text(40, k)}.${k}`, text(1_000, i + k)]),
    ),
    events: [],
    depth: i,
  })
  return {
    pruned: false,
    message: text(64_000, 7),
    evidence: {
      version: 1,
      captured_at_ms: at,
      settled: true,
      trace_id: 'a'.repeat(32),
      origin_span_id: '149'.padStart(16, '0'),
      propagated_through: [],
      trace_tags: {},
      spans: Array.from({ length: 150 }, (_, i) => span(i)),
      logs: Array.from({ length: 200 }, (_, i) => ({
        timestamp_unix_nano: (at - 1000 + i) * 1e6,
        severity_text: 'ERROR',
        body: text(2_000, i),
        attributes: {},
      })),
      worker: { service_name: 'worker-0', version: '1.0.0' },
      truncated: { spans: 12, logs: 0, attributes: 0 },
    },
  }
}
