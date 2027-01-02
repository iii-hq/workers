import {
  type FocusEvent,
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { type Places, placesOf } from './places'
import type { ThreadRelationshipTreeRow } from './threadRelationships'

/** Long enough to cross into a row's menu, too short to notice. */
const RELEASE_MS = 200

/**
 * The places of the rows, which stay as they are while the pointer or the
 * keyboard is in the list. A row sorted by status would otherwise jump away
 * at the moment somebody clicks it: opening a chat is what loads its status.
 * The rows themselves stay live, only their order waits.
 *
 * React's enter, leave, focus and blur follow the component tree, so a row's
 * open menu, drawn elsewhere on the page, counts as part of the list.
 */
export function useHeldPlaces(
  rows: readonly ThreadRelationshipTreeRow[],
  listRef: RefObject<HTMLElement | null>,
) {
  const wanted = useMemo(() => placesOf(rows), [rows])
  const wantedRef = useRef(wanted)
  useEffect(() => {
    wantedRef.current = wanted
  }, [wanted])
  const [held, setHeld] = useState<Places | null>(null)
  const inside = useRef({ pointer: false, focus: null as Element | null })
  const timer = useRef<number | undefined>(undefined)

  const hold = useCallback(() => {
    window.clearTimeout(timer.current)
    setHeld((places) => places ?? wantedRef.current)
  }, [])
  const release = useCallback(() => {
    window.clearTimeout(timer.current)
    if (inside.current.pointer || inside.current.focus) return
    timer.current = window.setTimeout(() => setHeld(null), RELEASE_MS)
  }, [])
  useEffect(() => () => window.clearTimeout(timer.current), [])

  // A focused row that is removed (its chat was deleted) sends no blur, and
  // a list that goes with its last row no leave.
  useEffect(() => {
    if (rows.length === 0 && inside.current.pointer) {
      inside.current.pointer = false
      release()
    }
    if (inside.current.focus && !inside.current.focus.isConnected) {
      inside.current.focus = null
      release()
    }
  })

  const holdProps = {
    onPointerEnter: () => {
      inside.current.pointer = true
      hold()
    },
    onPointerLeave: () => {
      inside.current.pointer = false
      release()
    },
    onPointerCancel: () => {
      inside.current.pointer = false
      release()
    },
    onFocus: ({ target }: FocusEvent) => {
      // A click leaves the focus on its row for good. Only the keyboard's
      // focus holds the list, or an open menu's.
      const inMenu = !listRef.current?.contains(target)
      if (!inMenu && !target.matches(':focus-visible')) return
      inside.current.focus = target
      hold()
    },
    onBlur: () => {
      inside.current.focus = null
      release()
    },
  }
  return {
    places: held ?? wanted,
    /** The list is in use: nothing in it may move a row. */
    holding: held !== null,
    holdProps,
    /** Take the order the tree asks for now, held or not. */
    update: () => setHeld((places) => places && wantedRef.current),
  }
}
