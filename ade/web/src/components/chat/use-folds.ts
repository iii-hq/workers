import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { type FlatTimelineRow, rowEntryIds } from './transcript-window'
import { closedEntries, type Fold, foldRows, foldView } from './turn-folds'

const NO_KEYS: ReadonlySet<string> = new Set()
const NO_CHOICE: ReadonlyMap<string, boolean> = new Map()

/** A turn's line or one of updates, by its key (`turn:…`, `updates:…`). */
const kindOf = (key: string) => key.slice(0, key.indexOf(':'))

/** How long the rows of a fold take to go, as in fold-line.css. */
export const LEAVE_MS = 220

/**
 * Which folds of the list are open: the one place that knows. All are closed
 * until somebody opens one. A fold that takes rows away that were on screen,
 * as a turn does when it ends, asks first whether somebody is at them.
 */
export function useFolds(
  rows: FlatTimelineRow[],
  /** The same array as long as no fold is another one. */
  folds: readonly Fold[],
  {
    isInUse,
    focusMessageId,
    still,
  }: {
    /** Whether the reader is at one of these rows, by key. */
    isInUse: (rowKeys: readonly string[]) => boolean
    /** A landing on a hidden entry opens its fold. */
    focusMessageId?: string | null
    /** Rows go at once: the person asked for less motion. */
    still: boolean
  },
) {
  const [chosen, setChosen] = useState(NO_CHOICE)
  // As of the last commit.
  const shownRef = useRef<{
    rows: readonly FlatTimelineRow[]
    folds: readonly Fold[]
    isOpen: (key: string) => boolean
  }>({ rows: [], folds: [], isOpen: () => false })
  // Entries behind a closed line whose rows are still on their way out.
  const [leaving, setLeaving] = useState(NO_KEYS)
  /** Lets the rows go that a fold takes off the screen. */
  const leave = useCallback(
    ({ hidden }: Fold) => {
      if (still) return
      const going = shownRef.current.rows
        .flatMap(rowEntryIds)
        .filter((id) => hidden.has(id))
      if (going.length === 0) return
      setLeaving((current) => new Set([...current, ...going]))
    },
    [still],
  )
  const setOpen = useCallback(
    (key: string, open: boolean) => {
      setChosen((current) => new Map(current).set(key, open))
      const fold = shownRef.current.folds.find((one) => one.key === key)
      if (!fold) return
      if (!open) leave(fold)
      else {
        setLeaving((current) => {
          const next = [...current].filter((id) => !fold.hidden.has(id))
          return next.length === current.size ? current : new Set(next)
        })
      }
    },
    [leave],
  )
  useEffect(() => {
    if (leaving.size === 0) return
    const timer = window.setTimeout(() => setLeaving(NO_KEYS), LEAVE_MS)
    return () => window.clearTimeout(timer)
  }, [leaving])
  // A closed fold that takes in one more row: that one goes, in the render it
  // is folded in, and what was behind the line stays there.
  const [seen, setSeen] = useState(folds)
  if (seen !== folds) {
    setSeen(folds)
    const { folds: before, isOpen: wasOpen } = shownRef.current
    const keys = new Set(folds.map(({ key }) => key))
    const joined = before.filter(({ key }) => !keys.has(key) && wasOpen(key))
    for (const fold of folds) {
      if (chosen.get(fold.key) || before.includes(fold)) continue
      if (!before.some(({ key }) => key === fold.key)) continue
      // Two lines of a kind became one, and the other one was open.
      if (
        joined.some(
          ({ key, hidden }) =>
            kindOf(key) === kindOf(fold.key) &&
            [...hidden].some((id) => fold.hidden.has(id)),
        )
      )
        setOpen(fold.key, true)
      else leave(fold)
    }
  }

  // Folds whose rows were on screen a moment ago, and whether they stood under
  // an open line there. They stay for this one render, so that it can be seen
  // who is at them.
  const ended = useMemo(() => {
    const shown = shownRef.current
    const known = new Set(shown.folds.map(({ key }) => key))
    const fresh = folds.filter(({ key }) => !chosen.has(key) && !known.has(key))
    if (fresh.length === 0 || shown.rows.length === 0) return NO_CHOICE
    const onScreen = new Set(shown.rows.flatMap(rowEntryIds))
    const open = new Set(
      shown.folds.flatMap((fold) =>
        shown.isOpen(fold.key) ? [...fold.hidden] : [],
      ),
    )
    return new Map(
      fresh
        .filter(({ hidden }) => [...hidden].some((id) => onScreen.has(id)))
        .map(({ key, hidden }) => [
          key,
          [...hidden].some((id) => open.has(id)),
        ]),
    )
  }, [folds, chosen])

  const isOpen = useCallback(
    (key: string) => chosen.get(key) ?? ended.has(key),
    [chosen, ended],
  )
  const hidden = useMemo(() => closedEntries(folds, isOpen), [folds, isOpen])
  // A line that is new comes one draw later than its turn ends, before anything
  // is shown: the list first sees where its reader is without it.
  const lined = useMemo(() => {
    const now = folds.filter(({ key }) => ended.get(key) !== false)
    return now.length === folds.length ? folds : now
  }, [folds, ended])
  const view = useMemo(
    () => foldView(lined, isOpen, (id) => leaving.has(id)),
    [lined, isOpen, leaving],
  )
  const visible = useMemo(
    () => (folds.length > 0 ? foldRows(rows, view) : rows),
    [rows, folds, view],
  )

  useLayoutEffect(() => {
    shownRef.current = { rows: visible, folds, isOpen }
  }, [visible, folds, isOpen])
  useLayoutEffect(() => {
    if (ended.size === 0) return
    for (const fold of folds) {
      const wasOpen = ended.get(fold.key)
      if (wasOpen === undefined) continue
      const behind = rows.filter((row) =>
        rowEntryIds(row).some((id) => fold.hidden.has(id)),
      )
      setOpen(fold.key, wasOpen || isInUse(behind.map(({ key }) => key)))
    }
  }, [rows, folds, ended, isInUse, setOpen])
  // A turn that goes on after all has no fold. When it ends again, that is
  // another time to ask who is at it.
  useLayoutEffect(() => {
    const keys = new Set(folds.map(({ key }) => key))
    setChosen((current) => {
      const left = [...current].filter(([key]) => keys.has(key))
      return left.length === current.size ? current : new Map(left)
    })
  }, [folds])

  /** Opens what hides an entry, for good: a fold can stand in another one. */
  const reveal = useCallback(
    (entryId: string) => {
      for (const fold of folds) {
        if (fold.hidden.has(entryId)) setOpen(fold.key, true)
      }
    },
    [folds, setOpen],
  )
  // In the render the request arrives: it is handed back once the row is there.
  if (focusMessageId && hidden.has(focusMessageId)) reveal(focusMessageId)

  return {
    rows: visible,
    hidden,
    isOpen,
    setOpen,
    reveal,
    /** The next draw adds a line to what is on screen. */
    lineComes: lined !== folds,
  }
}
