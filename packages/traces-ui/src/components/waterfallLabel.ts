/**
 * Where a Waterfall row's duration label (and its "Most self time" tag) goes,
 * decided in pixels against the bar track's real width. The old rule
 * flipped the label into the bar's tail past 82% of the axis whatever the
 * bar's size, so a 1 ms bar at the end of a 4 s trace got near-black ink on
 * the dark card, and on a phone the flipped label ran left over the span
 * names.
 */

export type DurationLabelPlacement = 'after' | 'inside' | 'before' | 'hidden'

/** mono 12px advance, for estimating the duration text's width */
const DURATION_CHAR_PX = 7.25
/** the "Most self time" tag: 11px Inter text, its padding and the gap
 *  before it */
export const SELF_TIME_TAG_PX = 106
/** room kept between the label and the bar or the track's edges */
const LABEL_GAP_PX = 8
/** inset from the bar's end when the label sits inside it (clears the ring) */
const INSIDE_INSET_PX = 12

export function durationLabelWidth(text: string, withTag: boolean): number {
  return (
    Math.ceil(text.length * DURATION_CHAR_PX) + (withTag ? SELF_TIME_TAG_PX : 0)
  )
}

/**
 * After the bar when the track has room there; else inside the bar's tail
 * when the bar is wide enough to hold it; else before the bar; else hidden
 * (the hover card and the row's accessible name still carry the number).
 */
export function placeDurationLabel({
  leftPct,
  widthPct,
  trackPx,
  labelPx,
}: {
  leftPct: number
  widthPct: number
  trackPx: number
  labelPx: number
}): DurationLabelPlacement {
  if (trackPx <= 0) return 'after'
  const barLeft = (leftPct / 100) * trackPx
  const barWidth = (widthPct / 100) * trackPx
  const after = trackPx - barLeft - barWidth
  if (after >= labelPx + LABEL_GAP_PX) return 'after'
  if (barWidth >= labelPx + INSIDE_INSET_PX + LABEL_GAP_PX) return 'inside'
  if (barLeft >= labelPx + LABEL_GAP_PX) return 'before'
  return 'hidden'
}
