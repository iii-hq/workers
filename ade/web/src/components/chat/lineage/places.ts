/**
 * iii's addition to T3 Code's lineage: where each row stands and whether it is
 * folded away, apart from the rows themselves. A list somebody is pointing at
 * keeps the places it had while its rows go on showing the live state.
 */
import type { ThreadRelationshipTreeRow } from './threadRelationships'

export interface Place {
  readonly rank: number
  /** Finished: under "Previous agents". */
  readonly previous: boolean
}
export type Places = ReadonlyMap<string, Place>

type Rows = readonly ThreadRelationshipTreeRow[]

/** T3 Code's `isFinishedAgentStatus`, in the words iii has. */
export const isFinishedAgentStatus = (status: string | null) =>
  ['completed', 'failed', 'limited', 'interrupted', 'idle'].includes(
    status ?? '',
  )

/** A finished agent with a chat still at work under it is not "previous". */
const isPrevious = ({ edge, children }: ThreadRelationshipTreeRow): boolean =>
  isFinishedAgentStatus(edge.status) && children.every(isPrevious)

export function placesOf(rows: Rows): Places {
  const places = new Map<string, Place>()
  const walk = (siblings: Rows) => {
    siblings.forEach((row, rank) => {
      places.set(row.threadId, {
        rank,
        previous:
          row.edge.kind === 'subagent' &&
          // Not the parent: its edge has this chat's state, not its own.
          row.edge.targetThreadId === row.threadId &&
          isPrevious(row),
      })
      walk(row.children)
    })
  }
  walk(rows)
  return places
}

/**
 * The rows in their places. One that came since has none and is left out.
 * `flat`: none is folded away, as inside an open "Previous agents".
 */
export function placeRows(
  rows: Rows,
  places: Places,
  { flat = false }: { flat?: boolean } = {},
): { current: Rows; previous: Rows } {
  const placed = rows
    .flatMap((row) => {
      const place = places.get(row.threadId)
      return place ? [{ row, place }] : []
    })
    .sort((left, right) => left.place.rank - right.place.rank)
  const pick = (previous: boolean) =>
    placed.flatMap(({ row, place }) =>
      (place.previous && !flat) === previous ? [row] : [],
    )
  return { current: pick(false), previous: pick(true) }
}
