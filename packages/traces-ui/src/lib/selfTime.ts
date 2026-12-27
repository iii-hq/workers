/**
 * Self time: how long a span spent in its own code, its children's time
 * taken out. The Waterfall's "Slowest" tag marks the span with the most of
 * it — total duration would always pick the root (it spans everything),
 * and the slowest LEAF tagged a 1 ms publish under a 4 s handler.
 */

import type { VisualizationSpan } from './traceTransform'

/**
 * A span's duration minus the time covered by its direct children, with
 * overlapping (parallel) children counted once and clipped to the span.
 * Times come from the waterfall's percent geometry over `totalMs`.
 */
export function selfTimeMs(
  span: VisualizationSpan,
  children: readonly VisualizationSpan[],
  totalMs: number,
): number {
  const start = (span.start_percent / 100) * totalMs
  const end = start + span.duration_ms
  const intervals = children
    .map((c) => {
      const s = (c.start_percent / 100) * totalMs
      return [Math.max(s, start), Math.min(s + c.duration_ms, end)] as const
    })
    .filter(([s, e]) => e > s)
    .sort((a, b) => a[0] - b[0])
  let covered = 0
  let runStart = Number.NaN
  let runEnd = Number.NaN
  for (const [s, e] of intervals) {
    if (Number.isNaN(runStart) || s > runEnd) {
      if (!Number.isNaN(runStart)) covered += runEnd - runStart
      runStart = s
      runEnd = e
    } else if (e > runEnd) {
      runEnd = e
    }
  }
  if (!Number.isNaN(runStart)) covered += runEnd - runStart
  return Math.max(0, span.duration_ms - covered)
}

/**
 * The span with the most self time, or null when there's nothing to compare
 * (fewer than two spans, or nothing finished). Running spans are skipped:
 * their time is still growing. `eligible` drops spans the view never shows
 * (engine routing), so the tag always lands on a row that exists.
 */
export function slowestBySelfTime(
  spans: readonly VisualizationSpan[],
  totalMs: number,
  eligible: (span: VisualizationSpan) => boolean = () => true,
): { spanId: string; selfMs: number } | null {
  if (spans.length < 2) return null
  const childrenOf = new Map<string, VisualizationSpan[]>()
  for (const s of spans) {
    if (!s.parent_span_id) continue
    const list = childrenOf.get(s.parent_span_id)
    if (list) list.push(s)
    else childrenOf.set(s.parent_span_id, [s])
  }
  let best: { spanId: string; selfMs: number } | null = null
  for (const s of spans) {
    if (s.pending || !eligible(s)) continue
    const self = selfTimeMs(s, childrenOf.get(s.span_id) ?? [], totalMs)
    if (!best || self > best.selfMs) best = { spanId: s.span_id, selfMs: self }
  }
  return best
}
