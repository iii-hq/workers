import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ConvNode } from '@/lib/conversation-tree'

/** Long enough to cross into a row's menu, too short to notice. */
const LEFT_MS = 200
/** A pointer that lies still this long isn't on its way to a row. */
const STILL_MS = 5_000

type Places = ReadonlyMap<string, number>

const placesOf = (roots: readonly ConvNode[]): Places =>
  new Map(roots.map(({ conversation }, place) => [conversation.id, place]))

/**
 * The rows in the places they had. A chat that came since stands below them,
 * where it moves none; the open one, which the person just made, stands where
 * the list wants it.
 */
export function inHeldPlaces(
  roots: readonly ConvNode[],
  held: Places,
  openId: string | null,
): ConvNode[] {
  const placed = roots.map((root, index) => {
    const { id } = root.conversation
    const own = held.get(id)
    if (own !== undefined) return { root, place: own }
    if (id !== openId) return { root, place: Number.POSITIVE_INFINITY }
    const next = roots
      .slice(index + 1)
      .find(({ conversation }) => held.has(conversation.id))
    return {
      root,
      place: next
        ? (held.get(next.conversation.id) as number) - 0.5
        : Number.POSITIVE_INFINITY,
    }
  })
  return placed
    .sort((a, b) => (a.place === b.place ? 0 : a.place - b.place))
    .map(({ root }) => root)
}

/**
 * Keeps the order of the list's main rows while somebody is about to pick one.
 * Sorted by activity, a row would otherwise move away under the pointer, and
 * the click opens its neighbor. The rows stay live, only their order waits:
 * until the pointer leaves, or lies still, or no key was pressed for a while.
 * Another `sort` is the person's own wish and shows at once.
 *
 * React's events follow the component tree, so a row's open menu, drawn
 * elsewhere on the page, counts as part of the list.
 */
export function useSteadyOrder(
  roots: ConvNode[],
  { sort, openId }: { sort: string; openId: string | null },
) {
  const [held, setHeld] = useState<{ places: Places; sort: string } | null>(
    null,
  )
  const latest = useRef({ roots, sort })
  latest.current = { roots, sort }
  const until = useRef(0)
  const timer = useRef<number | undefined>(undefined)

  const wait = useCallback((ms: number) => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      const left = until.current - Date.now()
      if (left > 0) return wait(left)
      timer.current = undefined
      setHeld(null)
    }, ms)
  }, [])
  useEffect(() => () => window.clearTimeout(timer.current), [])

  const hold = useCallback(() => {
    // Every move of the pointer comes here: a running timer only learns of it.
    until.current = Date.now() + STILL_MS
    if (timer.current !== undefined) return
    const { roots, sort } = latest.current
    setHeld({ places: placesOf(roots), sort })
    wait(STILL_MS)
  }, [wait])
  const leave = useCallback(() => {
    if (timer.current === undefined) return
    until.current = 0
    wait(LEFT_MS)
  }, [wait])

  const places = held?.sort === sort ? held.places : undefined
  return {
    roots: useMemo(
      () => (places ? inHeldPlaces(roots, places, openId) : roots),
      [roots, places, openId],
    ),
    holdProps: {
      onPointerMove: hold,
      onPointerDown: hold,
      onPointerLeave: leave,
      onPointerCancel: leave,
      onKeyDown: hold,
    },
  }
}
