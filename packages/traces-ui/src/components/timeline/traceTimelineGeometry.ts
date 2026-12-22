/**
 * Pure geometry for the detail Timeline (`TraceTimeline`) and the shared
 * ruler thinning the Waterfall uses too. Kept out of the components so the
 * rules that keep the axis honest are unit-tested.
 */

export interface BarInput {
  /** ms from the trace start */
  startTime: number
  /** ms from the trace start; null while the span is still running */
  endTime?: number | null
  /** the packed line the bar sits on */
  line: number
  /** index of the parent bar in the same array (parents come first) */
  parentIndex: number | null
}

export interface BarGeometryOptions {
  /** the trace's length in ms — the axis runs [0, total] */
  total: number
  /** the axis' pixel width, between the side paddings */
  innerWidth: number
  /** where the axis starts (the left padding) */
  paddingX: number
  minWidth: number
  /** a child's left edge sits at least this far right of its parent's */
  depthIndent: number
  /** breathing room between sequential bars on one line */
  siblingGap: number
}

export interface BarRect {
  left: number
  width: number
}

/**
 * Bars at their real times, every one of them inside the axis.
 *
 * A bar starts at its start time and ends at its end time. Three nudges
 * keep it readable, and each one is capped so it can never push a bar past
 * the axis' end: a child's left edge sits `depthIndent` inside its
 * parent's (a child starting on its parent's instant still reads as its
 * child), a bar never overlaps the one before it on its line, and a bar is
 * at least `minWidth` wide where its line has the room — up to the next
 * bar's real start, and pulled back from the axis' end but never over the
 * bar before it. Where the room runs out it gives way, down to
 * `HARD_MIN_BAR_PX`, instead of shoving its neighbours along: on a phone a
 * dozen minimum-width bars cascaded into a pile at the axis' end. The
 * minimum width also stops at the parent's end, so a 674 µs child at the
 * tail of its parent no longer pokes out past it (its real end still may:
 * a call can outlive the span that made it). Labels
 * never widen a bar — sizing bars to
 * their names laid a dozen 1 ms spans end to end past the axis' end, where
 * nothing could reach them, and drew them out of scale.
 */
/** the floor a bar shrinks to rather than overlap its neighbour */
export const HARD_MIN_BAR_PX = 4

export function placeBars(
  bars: readonly BarInput[],
  opts: BarGeometryOptions,
): BarRect[] {
  const { total, innerWidth, paddingX, minWidth, depthIndent, siblingGap } =
    opts
  const pxPerMs = total > 0 ? innerWidth / total : 0
  const axisEnd = paddingX + innerWidth
  // the last left edge that still leaves room for the hard floor
  const hardLastLeft = Math.max(paddingX, axisEnd - HARD_MIN_BAR_PX)
  const startX = (bar: BarInput) =>
    paddingX + Math.min(Math.max(bar.startTime, 0), total) * pxPerMs
  // Each bar's room: up to the real start of the next bar on its line.
  const nextStartX: number[] = bars.map(() => axisEnd)
  const byLine = new Map<number, number[]>()
  bars.forEach((bar, i) => {
    const list = byLine.get(bar.line)
    if (list) list.push(i)
    else byLine.set(bar.line, [i])
  })
  for (const indices of byLine.values()) {
    indices.sort((a, b) => startX(bars[a]) - startX(bars[b]) || a - b)
    for (let k = 0; k + 1 < indices.length; k++) {
      nextStartX[indices[k]] = startX(bars[indices[k + 1]])
    }
  }
  const out: BarRect[] = []
  const lineRight = new Map<number, number>()
  bars.forEach((bar, i) => {
    const start = Math.min(Math.max(bar.startTime, 0), total)
    const end = Math.min(Math.max(bar.endTime ?? total, start), total)
    let left = paddingX + start * pxPerMs
    if (bar.parentIndex != null && out[bar.parentIndex]) {
      left = Math.max(left, out[bar.parentIndex].left + depthIndent)
    }
    const prevRight = lineRight.get(bar.line)
    const floor = prevRight != null ? prevRight + siblingGap : paddingX
    left = Math.max(left, floor)
    // where padding a short bar out to the minimum width has to stop: the
    // axis' end, and the parent's end for a child that starts inside it
    const parent = bar.parentIndex != null ? out[bar.parentIndex] : undefined
    const parentRight = parent ? parent.left + parent.width : axisEnd
    const capRight =
      parent && paddingX + start * pxPerMs < parentRight
        ? Math.min(axisEnd, parentRight)
        : axisEnd
    const room = Math.min(nextStartX[i] - siblingGap, capRight)
    // pull back from the end for the minimum width only when nothing
    // follows on the line
    if (nextStartX[i] >= axisEnd) {
      left = Math.min(left, Math.max(capRight - minWidth, floor))
    }
    left = Math.min(
      left,
      hardLastLeft,
      Math.max(paddingX, capRight - HARD_MIN_BAR_PX),
    )
    const wanted = Math.max(
      Math.min(left + minWidth, room),
      left + HARD_MIN_BAR_PX,
    )
    const right = Math.min(Math.max(paddingX + end * pxPerMs, wanted), axisEnd)
    const width = Math.max(right - left, 0)
    out.push({ left, width })
    lineRight.set(bar.line, left + width)
  })
  return out
}

export type OutsideLabelSide = 'after' | 'before'

/**
 * Where a bar's name goes when it doesn't fit inside the bar: in the free
 * room after it on its line (up to the next bar or the axis' end), else
 * before it (back to the previous bar or the axis' start), else nowhere —
 * the bar keeps its truncated in-bar label. Returns one entry per bar,
 * `null` for the bars whose label fits inside or has nowhere to go.
 */
export function outsideLabelSides(
  rects: readonly BarRect[],
  lines: readonly number[],
  labelWidths: readonly number[],
  axis: { start: number; end: number },
  gap: number,
  extra: {
    /** the width the name needs INSIDE its bar (padding, glyph), when it
     *  differs from the bare text width beside it */
    fitWidths?: readonly number[]
    /** a label before its bar never starts left of this — the parent's
     *  connector rail, which a label laid over it used to hide */
    minLeft?: readonly (number | undefined)[]
  } = {},
): Array<OutsideLabelSide | null> {
  const out: Array<OutsideLabelSide | null> = rects.map(() => null)
  const byLine = new Map<number, number[]>()
  rects.forEach((_, i) => {
    const list = byLine.get(lines[i])
    if (list) list.push(i)
    else byLine.set(lines[i], [i])
  })
  // Labels already placed on a line claim their room, so two neighbours
  // never both write into the same gap.
  for (const indices of byLine.values()) {
    indices.sort((a, b) => rects[a].left - rects[b].left)
    let claimedTo = axis.start
    indices.forEach((i, k) => {
      const rect = rects[i]
      const need = labelWidths[i]
      const right = rect.left + rect.width
      const nextLeft =
        k + 1 < indices.length ? rects[indices[k + 1]].left : axis.end
      if ((extra.fitWidths?.[i] ?? need) <= rect.width) {
        claimedTo = right
        return
      }
      if (nextLeft - right >= need + gap * 2) {
        out[i] = 'after'
        claimedTo = right + gap + need
        return
      }
      const from = Math.max(claimedTo, extra.minLeft?.[i] ?? axis.start)
      if (rect.left - from >= need + gap * 2) out[i] = 'before'
      claimedTo = right
    })
  }
  return out
}

const RULER_STEPS: ReadonlyArray<readonly number[]> = [
  [0, 0.25, 0.5, 0.75, 1],
  [0, 0.5, 1],
  [0, 1],
]

/**
 * The ruler fractions that get a label at this width: the quarters when
 * they fit, else halves, else just the two ends — so labels never run
 * together ("19.24ms25.65ms") on a narrow pane. `minStepPx` is the room
 * two neighbouring labels need, which depends on how they are anchored.
 */
export function rulerLabelFractions(
  widthPx: number,
  minStepPx: number,
): readonly number[] {
  for (const fractions of RULER_STEPS) {
    const step = fractions[1] - fractions[0]
    if (step * widthPx >= minStepPx) return fractions
  }
  // too narrow for both ends: the total alone says the most
  return [1]
}
