import { createMemo, createSignal } from '@iii-dev/native-ui'
import type { Letter } from './model/api'
import { kindText, reasonKey, searchText } from './model/letters'
import { lettersOf, readingOf } from './store'

/** The letters of a queue under a kind and a search, and the ones picked among them. */
export function usePicking(queue: () => string, first?: string | null) {
  const [kind, setKind] = createSignal<string | null>(first ?? null)
  const [reason, setReason] = createSignal<string | null>(null)
  const [text, setText] = createSignal('')
  const [picked, setPicked] = createSignal<ReadonlySet<string>>(new Set())
  const reading = () => readingOf(queue())
  const shown = createMemo((): readonly Letter[] => {
    const words = text().trim().toLowerCase().split(/\s+/).filter(Boolean)
    const only = reading().kinds.some((k) => k.value === kind()) ? kind() : null
    const all = lettersOf(queue())
    const why = reading().reasons.some((r) => r.key === reason()) ? reason() : null
    if (!only && !why && !words.length) return all
    return all.filter(
      (l) =>
        (!only || kindText(l, reading()) === only) &&
        (!why || reasonKey(l) === why) &&
        words.every((word) => searchText(l).includes(word)),
    )
  })
  /** What the buttons act on: the picked ones that are still shown, else all that are shown. */
  const chosen = createMemo(() => shown().filter((l) => picked().has(l.id)))
  const target = () => (chosen().length ? chosen() : shown())
  const toggle = (id: string, on: boolean) => {
    const next = new Set(picked())
    if (on) next.add(id)
    else next.delete(id)
    setPicked(next)
  }
  return { kind, setKind, reason, setReason, text, setText, picked, setPicked, reading, shown, chosen, target, toggle }
}
export type Picking = ReturnType<typeof usePicking>
