/**
 * What each worker of an environment is told (`/config`): the fields somebody
 * set, the ones the code or iii cloud keep, the draft that gathers changes,
 * and the versions it had. Values are of any kind: what they are for is not
 * said by anybody, so nothing here claims to know it.
 */

import type { JsonValue } from '@iii-dev/native-ui'
import { among, list, num, obj, str, time } from './api'
import { clean } from './logs'
import { isHidden } from './secret'
import { and } from './words'

export interface Field {
  worker: string
  key: string
  /** What is in use, and what the draft has: the same where nobody changed it. */
  value: JsonValue
  draft: JsonValue
  /** Where the draft has it from: `ui` is here. */
  source: 'default' | 'manifest' | 'managed' | 'ui'
  /** It may be changed here: a secret's never is. */
  editable: boolean
  /** Its name or what it is says that it is a secret: it isn't shown, nor sent. */
  hidden: boolean
  /** The groups that restart to read it; none: it is read at once. */
  groups: readonly string[]
  changed: boolean
}
export interface Config {
  /** The version in use; 0: nobody set anything yet. */
  version: number
  workers: readonly { name: string; ours: boolean | null; fields: readonly Field[] }[]
}
export interface ConfigVersion {
  number: number
  status: 'pending' | 'good' | 'failed'
  by: string | null
  at: number
  restarts: readonly string[]
}
export interface Change {
  worker: string
  key: string
  before: JsonValue
  after: JsonValue
}

export const same = (a: JsonValue, b: JsonValue): boolean => JSON.stringify(a ?? null) === JSON.stringify(b ?? null)
const SOURCE = ['default', 'manifest', 'managed', 'ui'] as const

export function readConfig(raw: unknown): Config | null {
  const o = obj(raw)
  const version = num(o?.version)
  if (!o || version === null || !Array.isArray(o.workers)) return null
  return {
    version,
    workers: list(o.workers).flatMap((entry) => {
      const w = obj(entry)
      const worker = str(w?.name)
      if (!w || !worker) return []
      const fields = list(w.fields).flatMap((f): Field[] => {
        const v = obj(f)
        const key = str(v?.key)
        if (!v || !key) return []
        const [value, draft] = [(v.value ?? null) as JsonValue, (v.draft ?? null) as JsonValue]
        const applies = str(v.applies) ?? ''
        const hidden = isHidden(key, value) || isHidden(key, draft)
        return [
          {
            worker,
            key,
            value,
            draft,
            source: among(v.source, SOURCE) ?? 'default',
            editable: v.editable === true && !hidden,
            hidden,
            groups: applies.startsWith('restart:') ? applies.slice(8).split(',').filter(Boolean) : [],
            changed: !same(value, draft),
          },
        ]
      })
      return [{ name: worker, ours: w.origin === 'path' ? true : w.origin === 'registry' ? false : null, fields }]
    }),
  }
}
const STATUS = ['pending', 'good', 'failed'] as const
export const readVersions = (raw: unknown): ConfigVersion[] | null => {
  const all = obj(raw)?.versions
  if (!Array.isArray(all)) return null
  return all
    .flatMap((entry) => {
      const v = obj(entry)
      const [number, at, status] = [num(v?.number), time(v?.applied_at), among(v?.status, STATUS)]
      if (!v || number === null || at === null || !status) return []
      return [{ number, at, status, by: str(v.applied_by), restarts: list(v.restarts).flatMap((g) => str(g) ?? []) }]
    })
    .sort((a, b) => a.number - b.number)
}
export const readChanges = (raw: unknown): Change[] | null => {
  const all = obj(raw)?.changes
  if (!Array.isArray(all)) return null
  return all.flatMap((entry) => {
    const c = obj(entry)
    const [worker, key] = [str(c?.worker), str(c?.key)]
    return c && worker && key
      ? [{ worker, key, before: (c.before ?? null) as JsonValue, after: (c.after ?? null) as JsonValue }]
      : []
  })
}

/** A field, among those of every worker. */
export const idOf = (f: Pick<Field, 'worker' | 'key'>): string => `${f.worker} ${f.key}`
export const fieldsOf = (c: Config): Field[] => c.workers.flatMap((w) => w.fields)
export const changedOf = (c: Config): Field[] => fieldsOf(c).filter((f) => f.changed)
/** What the draft changes, to know it again: another person may have added to it. */
export const draftMark = (c: Config): string =>
  JSON.stringify([c.version, changedOf(c).map((f) => [f.worker, f.key, f.draft])])
type Bare = (f: Field) => boolean
/** What of a draft can't be undone from here: what isn't shown isn't sent either, and what the file or iii cloud keeps isn't taken from here. */
export const stuckOf = (fields: readonly Field[], bare: Bare): Field[] =>
  fields.filter((f) => /^m/.test(f.source) || (isHidden(f.key, f.value) && !bare(f)))
/**
 * What undoes the rest: the value in use is set again, and the one that is known to be nobody's (`bare`) goes back to
 * where it came from: set again it would be somebody's, which no screen tells.
 */
export function dropOf(fields: readonly Field[], bare: Bare): Record<string, Record<string, JsonValue>> {
  const out: Record<string, Record<string, JsonValue>> = {}
  const stuck = stuckOf(fields, bare)
  for (const f of fields) if (!stuck.includes(f)) (out[f.worker] ??= {})[f.key] = bare(f) ? null : f.value
  return out
}

/** `timeout_ms` counts milliseconds: its own name says so. */
const UNITS: Record<string, string> = {
  ms: 'ms',
  s: 's',
  sec: 's',
  secs: 's',
  seconds: 's',
  min: 'min',
  mins: 'min',
  minutes: 'min',
  hours: 'h',
  days: 'days',
  km: 'km',
  kb: 'KB',
  mb: 'MB',
  mib: 'MiB',
  bytes: 'bytes',
  percent: '%',
}
const unitOf = (key: string): string => UNITS[/[_.-]([a-z]+)$/i.exec(key)?.[1].toLowerCase() ?? ''] ?? ''
const plain = (n: number): string => String(Math.round(n * 1e6) / 1e6)

/** A value in words: what it is, as short as it is; a secret never. */
export function said(key: string, v: JsonValue | undefined, unit = true): string {
  if (v === null || v === undefined) return 'nothing'
  if (isHidden(key, v)) return 'not shown'
  if (typeof v === 'boolean') return v ? 'on' : 'off'
  if (typeof v === 'number') return `${plain(v)}${unit && unitOf(key) ? ` ${unitOf(key)}` : ''}`
  if (typeof v === 'string') return clean(v, 200).replace(/\s+/g, ' ').trim() || 'empty'
  if (Array.isArray(v) && v.every((x) => typeof x !== 'object' || x === null))
    return clean(v.map((x) => said(key, x, false)).join(', '), 200) || 'none'
  return clean(JSON.stringify(v), 200)
}

/** Whether a change isn't shown, for what it was or for what it becomes. */
export const isUnseen = (c: Change): boolean => isHidden(c.key, c.before) || isHidden(c.key, c.after)
/** What of these isn't shown, by name: nobody applies what they weren't told of. null: all of it is. */
export function unseenText(changes: readonly Change[]): string | null {
  const all = changes.filter(isUnseen)
  if (!all.length) return null
  const how = changes.length === 1 ? 'It isn’t' : `${all.length} of them ${all.length === 1 ? 'isn’t' : 'aren’t'}`
  return `${how} shown here: ${and(all.map(idOf))}.`
}

/** Who restarts to read these, each once. */
export const restartsOf = (fields: readonly Pick<Field, 'groups'>[]): string[] => [
  ...new Set(fields.flatMap((f) => f.groups)),
]

/** The values a field had, the oldest first: what it was before anybody set it, and what each version made of it. */
export interface Past {
  value: JsonValue
  /** 0: before the first change that is known. */
  version: number
}
export function pastOf(
  id: string,
  versions: readonly ConfigVersion[],
  changes: ReadonlyMap<number, readonly Change[]>,
): Past[] {
  const out: Past[] = []
  for (const v of versions) {
    if (v.status === 'failed') continue
    const c = changes.get(v.number)?.find((x) => idOf(x) === id)
    if (!c) continue
    if (!out.length) out.push({ value: c.before, version: 0 })
    out.push({ value: c.after, version: v.number })
  }
  // The newest place of each value: a value it had twice is one mark.
  return out.filter((p, i) => !out.slice(i + 1).some((q) => same(p.value, q.value)))
}

/** 1, 2 or 5 and noughts: the first of them that isn't less. */
const round = (n: number): number => {
  const p = 10 ** Math.floor(Math.log10(n))
  return [1, 2, 5, 10].map((x) => x * p).find((x) => x >= n * (1 - 1e-9)) ?? n
}
/** Where a number may be turned to: from nothing to twice the most it ever was. Nobody says its limits: a field beside it takes any. */
export function rulerOf(numbers: readonly number[]): { min: number; max: number; step: number } | null {
  const most = Math.max(...numbers.map(Math.abs))
  if (!numbers.length || !Number.isFinite(most)) return null
  const max = most ? round(2 * most) : 10
  const whole = numbers.every(Number.isInteger)
  const step = whole ? Math.max(1, round(max / 100)) : round(max / 100)
  return { min: numbers.some((n) => n < 0) ? -max : 0, max, step }
}
