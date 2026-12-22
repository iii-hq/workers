import { batch, createEffect, createMemo, createSignal, type Hue, onCleanup } from '@iii-dev/native-ui'
import type { Letter } from './model/api'
import { fieldsOf, readySearch, reasonKey, searchText } from './model/letters'
import { isActing, lettersOf, readingOf } from './store'

const NONE: ReadonlySet<string> = new Set()

/**
 * The letters of a queue under a kind and a search, and the ones picked among
 * them. What the person set stays until they undo it, also when nothing is
 * left under it: a filter that went by itself would make the buttons about
 * messages nobody chose.
 */
export function usePicking(queue: () => string, first?: string | null) {
  /** The field a kind is in: without the others the queue may have no kinds any more. */
  const [asked, setAsked] = createSignal<{ field: string | null; value: string } | null>(
    first ? { field: null, value: first } : null,
  )
  const [why, setWhy] = createSignal<{ key: string; text: string } | null>(null)
  const [text, setWords] = createSignal('')
  const [picked, setPicks] = createSignal<ReadonlySet<string>>(NONE)
  /** Grows at each thing the person sets. */
  const [taps, setTaps] = createSignal(0)
  const byHand =
    <T>(set: (value: T) => void) =>
    (value: T): void =>
      batch(() => {
        setTaps((n) => n + 1)
        set(value)
      })
  const reading = () => readingOf(queue())
  const all = () => lettersOf(queue())
  const kind = () => asked()?.value ?? null
  const reason = () => why()?.key ?? null
  const isKind = (l: Letter): boolean => {
    const a = asked()
    const field = a?.field ?? reading().kind
    return !a || (!!field && fieldsOf(l.data)?.[field] === a.value)
  }
  const isReason = (l: Letter): boolean => !why() || reasonKey(l) === reason()
  /** Grows while a search is being made ready, a part at a time. */
  const [round, setRound] = createSignal(0)
  const looking = createMemo(() => {
    round()
    if (!text().trim() || readySearch(all())) return false
    const next = setTimeout(() => setRound((n) => n + 1), 0)
    onCleanup(() => clearTimeout(next))
    return true
  })
  const shown = createMemo((last: readonly Letter[]): readonly Letter[] => {
    if (looking()) return last
    const words = text().trim().toLowerCase().split(/\s+/).filter(Boolean)
    if (!asked() && !why() && !words.length) return all()
    return all().filter((l) => isKind(l) && isReason(l) && words.every((word) => searchText(l).includes(word)))
  }, all())
  /** The picked ones that are still shown. */
  const chosen = createMemo(() => shown().filter((l) => picked().has(l.id)))
  /** Whether the buttons are about the picked ones, also once these are gone: only a tap changes that. */
  const picks = createMemo<{ taps: number; on: boolean }>(
    (last) => (last.taps === taps() ? last : { taps: taps(), on: chosen().length > 0 }),
    { taps: -1, on: false },
  )
  /** The taps after which the picked ones were settled. */
  const [over, setOver] = createSignal(-1)
  const onPicks = () => picks().on && over() !== taps()
  const target = () => (onPicks() ? chosen() : shown())
  createEffect(() => {
    const a = asked()
    if (a && !a.field && reading().kind) setAsked({ ...a, field: reading().kind })
  })
  // The person settled all there was of it: what they set to do that is over.
  createEffect(() => {
    if (!isActing(queue()) || !all().length) return
    if (asked() && !all().some(isKind)) setAsked(null)
    if (why() && !all().some(isReason)) setWhy(null)
    if (onPicks() && !chosen().length) {
      setOver(taps())
      setPicks(NONE)
    }
  })
  /** The kinds there are, and the one that is asked for when none of it is left. */
  const kinds = (): { value: string; hue: Hue; count: number }[] => {
    const known = reading().kinds
    const value = kind()
    return value === null || known.some((k) => k.value === value)
      ? known
      : [...known, { value, hue: 'none', count: all().filter(isKind).length }]
  }
  /** So many hold more than is here: a search looks at the start of them. */
  const partly = (): string | null => {
    const n = text().trim() ? all().filter((l) => l.cut.length).length : 0
    return !n
      ? null
      : n === 1
        ? 'One message is too long to search whole: only its start was looked at.'
        : `${n} messages are too long to search whole: only their start was looked at.`
  }
  const setPicked = byHand<ReadonlySet<string>>(setPicks)
  return {
    /** What the person did to the list themselves. */
    by: () => [queue(), taps()],
    kind,
    kinds,
    setKind: byHand<string | null>((value) => setAsked(value === null ? null : { field: reading().kind, value })),
    reason,
    why,
    setReason: byHand<string | null>((key) => {
      const known = reading().reasons.find((r) => r.key === key)
      setWhy(known ? { key: known.key, text: known.text } : null)
    }),
    text,
    setText: byHand<string>(setWords),
    picked,
    setPicked,
    reading,
    shown,
    chosen,
    onPicks,
    target,
    toggle: (id: string, on: boolean) => {
      const next = new Set(picked())
      if (on) next.add(id)
      else next.delete(id)
      setPicked(next)
    },
    /** The other filters off. */
    showAll: byHand<void>(() => {
      setAsked(null)
      setWhy(null)
    }),
    partly,
    /** While true, what is shown is not yet what the search finds. */
    looking,
    filtered: () => !!asked() || !!why() || !!text().trim(),
  }
}
export type Picking = ReturnType<typeof usePicking>
