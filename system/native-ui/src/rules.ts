/**
 * The Health widget's rules, pure: what stays past its limit for a while,
 * from the history (rolled forward with the samples) and the newest sample.
 *
 * - CPU at or above 85 % for 5 minutes: a warning (a busy CPU harms nothing).
 * - Memory at or above 90 % for a minute: a warning; 97 %, critical. Not on
 *   a Mac whose kernel calls its memory pressure normal: macOS fills the
 *   memory on purpose.
 * - A volume at or above 90 % full: a warning; 98 %, critical.
 * - A temperature within 5 °C of its sensor's limit (90 °C without one)
 *   for a minute: a warning; at the limit (100 °C without one), critical.
 *
 * A figure whose history the worker did not send is judged on its newest
 * value alone, except the CPU: a moment at 100 % is no warning.
 */
import { latest, minutes, num, type Points, pct, type Temp, tempLimits, trailing } from './data'

export type Level = 'ok' | 'warning' | 'danger'

export interface Finding {
  key: string
  level: Exclude<Level, 'ok'>
  text: string
}

export interface Check {
  key: 'cpu' | 'ram' | 'temp' | 'space'
  label: string
  /** The figure that decides it: the CPU, the memory, the hottest sensor, the fullest volume. */
  value: string
  level: Level
}

export interface HealthInput {
  /** The machine runs macOS. */
  mac: boolean
  step_s: number
  series: Record<string, Points>
  values: Record<string, number>
  temps: readonly Temp[]
  volumes: readonly { mount: string; total: number; used: number }[]
}

export const RULES = {
  cpu: { limit: 85, for_s: 300 },
  ram: { limit: 90, danger: 97, for_s: 60 },
  space: { limit: 90, danger: 98 },
  temp: { for_s: 60 },
} as const

export function checkHealth(input: HealthInput): { checks: Check[]; findings: Finding[] } {
  const now = (key: string) => num(input.values[key]) ?? latest(input.series[key])
  /** How long `key` has stayed at or above `limit`, newest points first; Infinity without a history. */
  const held = (key: string, limit: number) =>
    key in input.series ? trailing(input.series[key], limit) * input.step_s : Number.POSITIVE_INFINITY
  const findings: Finding[] = []
  const checks: Check[] = []

  const cpu = now('cpu')
  let level: Level = 'ok'
  const cpuHeld = 'cpu' in input.series ? held('cpu', RULES.cpu.limit) : 0
  if (cpu !== null && cpu >= RULES.cpu.limit && cpuHeld >= RULES.cpu.for_s) {
    level = 'warning'
    findings.push({ key: 'cpu', level, text: `CPU above ${RULES.cpu.limit}% for ${minutes(cpuHeld)}` })
  }
  checks.push({ key: 'cpu', label: 'CPU', value: `${pct(cpu)}%`, level })

  const ram = now('ram')
  // On a Mac `psi.mem` is the kernel's pressure level, 0 normal.
  const calmMac = input.mac && now('psi.mem') === 0
  level = 'ok'
  if (!calmMac && ram !== null && ram >= RULES.ram.limit && held('ram', RULES.ram.limit) >= RULES.ram.for_s) {
    level = ram >= RULES.ram.danger ? 'danger' : 'warning'
    const s = held('ram', RULES.ram.limit)
    findings.push({
      key: 'ram',
      level,
      text: `Memory at ${pct(ram)}%${Number.isFinite(s) ? ` for ${minutes(s)}` : ''}`,
    })
  }
  checks.push({ key: 'ram', label: 'Memory', value: `${pct(ram)}%`, level })

  // Temperatures: each sensor against its own limit; the check shows the closest to its limit.
  level = 'ok'
  let hottest: { c: number; gap: number } | null = null
  for (const t of input.temps) {
    const c = now(`temp:${t.id}`) ?? num(t.c)
    if (c === null) continue
    const lim = tempLimits(t.max)
    if (!hottest || lim.top - c < hottest.gap) hottest = { c, gap: lim.top - c }
    if (c < lim.danger || held(`temp:${t.id}`, lim.danger) < RULES.temp.for_s) continue
    const l: Finding['level'] = c >= lim.top ? 'danger' : 'warning'
    if (l === 'danger' || level === 'ok') level = l
    const own = typeof t.max === 'number'
    findings.push({
      key: `temp:${t.id}`,
      level: l,
      text:
        l === 'danger'
          ? `${t.label || t.id} at ${pct(c)} °C, at its limit`
          : own
            ? `${t.label || t.id} at ${pct(c)} °C, ${pct(lim.top - c)} °C under its limit`
            : `${t.label || t.id} at ${pct(c)} °C`,
    })
  }
  checks.push({ key: 'temp', label: 'Temperature', value: hottest ? `${pct(hottest.c)} °C` : '–', level })

  level = 'ok'
  let fullest: number | null = null
  for (const v of input.volumes) {
    const share = now(`space:${v.mount}`) ?? (v.total > 0 ? (v.used / v.total) * 100 : null)
    if (share === null) continue
    if (fullest === null || share > fullest) fullest = share
    if (share < RULES.space.limit) continue
    const l: Finding['level'] = share >= RULES.space.danger ? 'danger' : 'warning'
    if (l === 'danger' || level === 'ok') level = l
    findings.push({ key: `space:${v.mount}`, level: l, text: `${v.mount} ${pct(share)}% full` })
  }
  checks.push({ key: 'space', label: 'Space', value: fullest === null ? '–' : `${pct(fullest)}%`, level })

  // The critical ones first.
  findings.sort((a, b) => (a.level === b.level ? 0 : a.level === 'danger' ? -1 : 1))
  return { checks, findings }
}

/** `All normal`, `1 warning`, `2 critical · 1 warning`. */
export function headline(findings: readonly Finding[]): string {
  const d = findings.filter((f) => f.level === 'danger').length
  const w = findings.length - d
  if (!findings.length) return 'All normal'
  const warnings = w ? `${w} warning${w === 1 ? '' : 's'}` : ''
  return d ? `${d} critical${warnings ? ` · ${warnings}` : ''}` : warnings
}
