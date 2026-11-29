// A deployment from iii cloud's list as StageBar parts: the canvas's five stages, each as long as it took. A stage
// still going, or not reached, is as long as that stage took in the deployments that finished (`typical`).

import { STAGE_GROUPS, stageRows } from './model'
import type { BarPart } from './StageBar'
import type { CloudDeployment, Deploy } from './types'

type Stage = NonNullable<CloudDeployment['stages']>[number]

const took = (s: Stage, now: number) =>
  s.started_at ? Math.max(0, (s.finished_at ? Date.parse(s.finished_at) : now) - Date.parse(s.started_at)) : 0
const namesOf = (key: string) => STAGE_GROUPS.find(([k]) => k === key)?.[2] ?? [key]
const spent = (d: CloudDeployment, key: string, now: number) =>
  (d.stages ?? []).filter((s) => namesOf(key).includes(s.name)).reduce((sum, s) => sum + took(s, now), 0)

/** What each stage took, averaged over the finished deployments given. */
export function typicalStages(list: CloudDeployment[], now: number): Record<string, number> {
  const sums: Record<string, number[]> = {}
  for (const d of list) {
    if (!d.finished_at) continue
    for (const [key] of STAGE_GROUPS) {
      const ms = spent(d, key, now)
      if (ms > 0) (sums[key] ??= []).push(ms)
    }
  }
  return Object.fromEntries(Object.entries(sums).map(([k, v]) => [k, v.reduce((a, b) => a + b, 0) / v.length]))
}

/** ponytail: 10 s for a stage no finished deployment has timed; a real number once one has. */
const UNTIMED = 10_000

export function barOf(
  d: CloudDeployment,
  typical: Record<string, number>,
  now: number,
): { parts: BarPart[]; totalMs: number } {
  const asRecord = {
    ...d,
    stages: (d.stages ?? []).map((s) => ({
      name: s.name,
      status: s.status,
      detail: s.detail ?? null,
      started_at: s.started_at ?? null,
      finished_at: s.finished_at ?? null,
    })),
    release_row: null,
    outcome: d.status === 'failed' ? 'failed' : 'running',
  } as unknown as Deploy
  const parts = stageRows(asRecord).map((r): BarPart => {
    const own = spent(d, r.key, now)
    const usual = typical[r.key] ?? UNTIMED
    if (r.tone === 'live') {
      const ms = Math.max(own, usual)
      return { key: r.key, ms, state: 'run', fill: own / ms }
    }
    if (r.tone === 'ok') return { key: r.key, ms: own, state: 'done' }
    if (r.tone === 'alert') return { key: r.key, ms: own, state: 'failed' }
    return { key: r.key, ms: usual, state: 'next' }
  })
  return { parts, totalMs: parts.reduce((sum, p) => sum + p.ms, 0) }
}
