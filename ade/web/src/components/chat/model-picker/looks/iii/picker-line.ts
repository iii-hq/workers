/** Where the picker's line runs. Pure geometry; `PickerLine` measures and draws. */

export interface Spot {
  /** Where the line may leave the row, right of what it says. */
  end: number
  /** Where it arrives, left of the row's icon. */
  start: number
  y: number
}

const BEND = 6
/** Left of a column's text the line turns, and stops short of it. */
const TURN = 16
const STOP = 6

const round = (value: number) => Math.round(value * 2) / 2

/**
 * From one row to one in the next column: across, up or down, across. Always
 * the same commands, so that one path can move into the next.
 */
export function acrossTo(from: Spot, to: Spot): string {
  const x1 = round(from.end)
  const x2 = round(to.start - STOP)
  const turn = Math.max(round(to.start - TURN), x1)
  const y1 = round(from.y)
  const y2 = round(to.y)
  const bend = Math.min(BEND, Math.abs(y2 - y1) / 2, x2 - turn)
  const way = Math.sign(y2 - y1)
  return `M${x1} ${y1}L${Math.max(turn - bend, x1)} ${y1}Q${turn} ${y1} ${turn} ${y1 + way * bend}L${turn} ${y2 - way * bend}Q${turn} ${y2} ${turn + bend} ${y2}L${x2} ${y2}`
}

/**
 * On a phone the levels stand under the models: the line goes on from the
 * model to the side, down there, and comes back to the level.
 */
export function downTo(from: Spot, to: Spot, side: number): string {
  const turn = round(side)
  const y1 = round(from.y)
  const y2 = round(to.y)
  return `M${round(from.end)} ${y1}L${turn - BEND} ${y1}Q${turn} ${y1} ${turn} ${y1 + BEND}L${turn} ${y2 - BEND}Q${turn} ${y2} ${turn - BEND} ${y2}L${Math.min(round(to.end), turn - BEND)} ${y2}`
}

/** A row that is scrolled away: the line ends at the edge it went over. */
export function withinEdges(
  y: number,
  top: number,
  bottom: number,
): { y: number; hidden: 'above' | 'below' | null } {
  if (y < top) return { y: top, hidden: 'above' }
  if (y > bottom) return { y: bottom, hidden: 'below' }
  return { y, hidden: null }
}
