/**
 * Editing one key: what it holds, what the person made of it, and the save.
 * The edit is kept by key while the app runs, so folding the window, going
 * back or looking at another key never loses it.
 */

import { batch, createEffect, createMemo, createSignal, iii, on, untrack, withValueAt } from '@iii-dev/native-ui'
import { readable, state } from './api'
import type { FeedRow } from './feed'
import { listed } from './format'
import { hasUnsafeNumber, type Json, type Path, pathText, same } from './json'
import { beat, type Channel, feed } from './live'
import { at, type Conflict, changeCount, editsOf, planSave, withAt } from './save'
import { type Held, type KeyValue, save, useKey } from './values'

interface Draft {
  scope: string
  key: string
  /** The value the edit began from. */
  base: Json
  mine: Json
}

const drafts = new Map<string, Draft>()
const [draftList, setDraftList] = createSignal<readonly Draft[]>([])

/** The keys with changes not saved yet. */
export { draftList }

const idOf = (scope: string, key: string) => JSON.stringify([scope, key])
function keep(draft: Draft | null, scope: string, key: string): void {
  const id = idOf(scope, key)
  if (draft) drafts.set(id, draft)
  else if (!drafts.delete(id)) return
  setDraftList([...drafts.values()])
}

export const jsonText = (value: Json): string => JSON.stringify(value, null, 2)
/** A text longer than this is shown, not edited: the field would be slow to type in. */
const MAX_TEXT = 60_000

/** Something the person has to know, until the next thing they do. */
export interface Notice {
  tone: 'info' | 'warn' | 'alert'
  headline: string
  detail?: string
  /** A write that landed over another one: what it was and is. */
  over?: Conflict[]
}

export interface Question {
  conflicts: Conflict[]
  current: Json
}

export interface Editor {
  readonly scope: string
  readonly key: string
  readonly value: KeyValue
  readonly held: () => Held
  /** What is on screen: the person's, else the store's. undefined: nothing to show. */
  readonly draft: () => Json | undefined
  readonly base: () => Json | undefined
  readonly dirty: () => boolean
  readonly changes: () => number
  edit(path: Path, value: Json): void
  /** The text of the JSON tab, and why it is not JSON yet. */
  readonly text: () => string
  readonly textError: () => string | null
  type(text: string): void
  readonly textEditable: () => boolean
  discard(): void
  save(): Promise<void>
  readonly saving: () => boolean
  readonly notice: () => Notice | null
  /** The save stopped: the fields somebody else changed too. */
  readonly question: () => Question | null
  /** Answers it: `mine[i]` keeps the person's value of that field. */
  answer(mine: readonly boolean[]): Promise<void>
  dismiss(): void
  /** Writes it again after somebody deleted it. */
  restore(): Promise<void>
  /** Its changes seen since the app began to watch, the newest first. */
  readonly writes: () => FeedRow[]
}

export function useEditor(channel: Channel, scope: string, key: string): Editor {
  const value = useKey(channel, () => ({ scope, key }))
  const { held } = value
  const kept = drafts.get(idOf(scope, key))
  const [base, setBase] = createSignal<Json | undefined>(kept?.base, { equals: false })
  const [mine, setMine] = createSignal<Json | undefined>(kept?.mine, { equals: false })
  const [text, setText] = createSignal(kept ? jsonText(kept.mine) : '')
  const [textError, setTextError] = createSignal<string | null>(null)
  const [saving, setSaving] = createSignal(false)
  const [result, setResult] = createSignal<Notice | null>(null)
  const [question, setQuestion] = createSignal<Question | null>(null)
  const dirty = createMemo(() => {
    const [was, is] = [base(), mine()]
    return was !== undefined && is !== undefined && !same(was, is)
  })

  /** Starts over from `next`: no changes. */
  const adopt = (next: Json) => {
    batch(() => {
      setBase(() => next)
      setMine(() => next)
      setText(jsonText(next))
      setTextError(null)
    })
    keep(null, scope, key)
  }
  /** The person's value is now `next`. */
  const change = (next: Json) => {
    const from = base()
    if (from === undefined) return
    setMine(() => next)
    setResult(null)
    keep(same(from, next) ? null : { scope, key, base: from, mine: next }, scope, key)
  }
  // What the store holds is what is on screen, until the person changes something.
  createEffect(
    on(held, (now) => {
      if (now.status === 'ready' && !untrack(dirty) && !untrack(textError)) adopt(now.value)
    }),
  )

  const discard = () => {
    const now = held()
    const back = now.status === 'ready' ? now.value : base()
    setResult(null)
    setQuestion(null)
    if (back !== undefined) adopt(back)
  }

  const run = async () => {
    const [from, to] = [base(), mine()]
    if (from === undefined || to === undefined || saving()) return
    setSaving(true)
    setResult(null)
    try {
      const saved = await save(scope, key, from, to)
      batch(() => {
        switch (saved.kind) {
          case 'saved':
            value.show(saved.value)
            adopt(saved.value)
            iii.ui.toast(saved.line, 'success')
            break
          case 'nothing':
            discard()
            iii.ui.toast('It already holds this')
            break
          case 'overwrote':
            value.show(saved.value)
            adopt(saved.value)
            setResult({
              tone: 'warn',
              headline: "Saved over somebody's change",
              detail: 'It landed at the same moment. What it was and what it is now:',
              over: saved.conflicts,
            })
            break
          case 'partly':
            value.show(saved.value)
            setBase(() => saved.value)
            keep({ scope, key, base: saved.value, mine: to }, scope, key)
            setResult({ tone: 'alert', headline: saved.line })
            break
          case 'conflict':
            setQuestion({ conflicts: saved.conflicts, current: saved.current })
            break
          case 'gone':
            setResult({ tone: 'alert', headline: 'It is no longer there, so nothing was saved' })
            void value.reload()
            break
          case 'refused':
            setResult({ tone: 'alert', headline: 'Nothing was saved', detail: saved.why })
            break
          case 'failed':
            setResult({ tone: 'alert', headline: 'Nothing is known to be saved', detail: saved.why })
            void value.reload()
        }
      })
    } finally {
      setSaving(false)
    }
  }

  /** What somebody else did while the person was editing. */
  const meanwhile = createMemo((): Notice | null => {
    const now = held()
    const [from, to] = [base(), mine()]
    if (!dirty() || from === undefined || to === undefined) return null
    if (now.status === 'gone') {
      return {
        tone: 'alert',
        headline: 'It was deleted while you were editing',
        detail: 'Your value is still here. You can write it again.',
      }
    }
    if (now.status !== 'ready' || same(now.value, from)) return null
    const plan = planSave(from, to, now.value)
    const by = feed.ofKey(scope, key)[0]?.writer ?? 'Somebody'
    if (plan.kind === 'conflict') {
      const names = listed(plan.conflicts.map((c) => pathText(c.path) || 'the value'))
      return {
        tone: 'warn',
        headline: `${by} just changed ${names}`,
        detail: 'You changed it too. Saving shows both before anything is written.',
      }
    }
    const names = listed(editsOf(from, now.value).map((path) => pathText(path) || 'the value'))
    return {
      tone: 'info',
      headline: `${by} just wrote ${names}`,
      detail: 'Your changes do not touch it, so both will be kept.',
    }
  })

  return {
    scope,
    key,
    value,
    held,
    draft: mine,
    base,
    dirty,
    changes: createMemo(() => {
      const [was, is] = [base(), mine()]
      return was === undefined || is === undefined ? 0 : changeCount(was, is)
    }),
    edit(path, next) {
      const from = mine()
      if (from === undefined) return
      const to = withValueAt(from, path, next)
      change(to)
      setText(jsonText(to))
      setTextError(null)
    },
    text,
    textError,
    type(next) {
      setText(next)
      try {
        const parsed = JSON.parse(next) as Json
        setTextError(null)
        change(parsed)
      } catch (err) {
        setTextError(err instanceof Error ? err.message : 'It cannot be read')
      }
    },
    textEditable: () => text().length <= MAX_TEXT && !hasUnsafeNumber(base()),
    discard,
    save: run,
    saving,
    notice: () => result() ?? meanwhile(),
    question,
    async answer(keepMine) {
      const asked = question()
      const [from, to] = [base(), mine()]
      if (!asked || from === undefined || to === undefined) return
      let next: Json | undefined = asked.current
      const inside = (path: Path, outer: Path) => outer.every((step, i) => path[i] === step)
      for (const path of editsOf(from, to)) {
        if (!asked.conflicts.some((c) => inside(path, c.path))) next = withAt(next, path, at(to, path))
      }
      asked.conflicts.forEach((conflict, i) => {
        if (keepMine[i]) next = withAt(next, conflict.path, conflict.mine)
      })
      setQuestion(null)
      const [current, wanted] = [asked.current, next ?? null]
      if (same(current, wanted)) {
        adopt(current)
        iii.ui.toast('Kept the other value')
        return
      }
      batch(() => {
        setBase(() => current)
        setMine(() => wanted)
        setText(jsonText(wanted))
        setTextError(null)
      })
      keep({ scope, key, base: current, mine: wanted }, scope, key)
      await run()
    },
    dismiss() {
      setQuestion(null)
      setResult(null)
    },
    async restore() {
      const to = mine()
      if (to === undefined) return
      await writeNew(scope, key, to).then((why) => {
        if (why) setResult({ tone: 'alert', headline: 'It was not written', detail: why })
        else {
          value.show(to)
          adopt(to)
          iii.ui.toast('Written again', 'success')
        }
      })
    },
    writes: createMemo(() => {
      beat()
      return feed.ofKey(scope, key)
    }),
  }
}

/** Writes a key that is not there; why it was not, in words, else null. */
export async function writeNew(scope: string, key: string, value: Json): Promise<string | null> {
  try {
    return (await state.create(scope, key, value)) ? null : `${scope} already has a key ${key}.`
  } catch (err) {
    return readable(err)
  }
}
