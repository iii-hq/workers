/**
 * Editing one key: what it holds, what the person made of it, and the save.
 * Everywhere a key is open it has one editor, and the edit is kept by key while
 * the app runs: folding the window, going back or looking at another key never
 * loses it.
 */

import {
  batch,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  iii,
  on,
  onCleanup,
  untrack,
  withValueAt,
} from '@iii-dev/native-ui'
import { readable, state } from './api'
import { idOf, inTurn } from './doubts'
import { type FeedRow, stands } from './feed'
import { count, listed } from './format'
import { at, hasInfinity, hasUnsafeNumber, isOver, type Json, type Path, same } from './json'
import { beat, feed, pages } from './live'
import { type Changed, type Conflict, changeCount, editsOf, meets, namesOf, planSave, withEach } from './save'
import { type Held, type KeyValue, MAX_FIELDS, type Saved, save, useKey } from './values'

interface Draft {
  scope: string
  key: string
  /** The value the edit began from. */
  base: Json
  mine: Json
  /** The text of the JSON tab while it is not JSON yet: `mine` is what it was before. */
  text?: string
  /** The key was deleted while it was saved, and holds only `base`: what was written. */
  revived?: boolean
}

const drafts = new Map<string, Draft>()
const [draftList, setDraftList] = createSignal<readonly Draft[]>([])

/** The keys with changes not saved yet. */
export { draftList }

function keep(scope: string, key: string, draft: Omit<Draft, 'scope' | 'key'> | null): void {
  const id = idOf(scope, key)
  if (draft) drafts.set(id, { scope, key, ...draft })
  else if (!drafts.delete(id)) return
  setDraftList([...drafts.values()])
}

export const jsonText = (value: Json): string => JSON.stringify(value, null, 2)
/** More fields than are edited here: each key typed goes over them all. */
const isWide = (value: Json | undefined): boolean =>
  value !== undefined && isOver(value, Number.POSITIVE_INFINITY, MAX_FIELDS)
/** A text longer than this is shown, not edited, unless it is to be corrected: the field would be slow to type in. */
const MAX_TEXT = 60_000

/** A typed text as JSON, or why it is not JSON yet. */
export function readJson(text: string): { value: Json } | { why: string } {
  try {
    const value = JSON.parse(text) as Json
    // `1e400` is JSON, and reads as Infinity, which is not.
    return hasInfinity(value) ? { why: 'a number in it is too large' } : { value }
  } catch (err) {
    return { why: err instanceof Error ? err.message : 'it cannot be read' }
  }
}

/** Something the person has to know, until the next thing they do. */
export interface Notice {
  tone: 'info' | 'warn' | 'alert'
  headline: string
  detail?: string
  /** What changed without the person having asked for it. */
  over?: Changed[]
  /** The key came back with the save: it can be written whole, or removed. */
  revived?: boolean
}

/** Fields a save asks about one by one. */
const MAX_ASKED = 30

export interface Question {
  /** What is asked. */
  conflicts: Conflict[]
  current: Json
  /** The places that conflict: they are asked about as one when they are many. */
  places: Path[]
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
  /** It has more fields than are edited here. */
  readonly wide: () => boolean
  /** The text of the JSON tab, and why it cannot be saved as it is: `Not JSON yet: …`. */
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
  /** It was deleted while it was saved: it holds only `left` of `whole`. */
  revive(left: Json, whole: Json): void
  /** Its changes seen since the app began to watch, the newest first. */
  readonly writes: () => FeedRow[]
  /** The last of them, and who made it as far as that is known: somebody else may have written since. */
  readonly last: () => { row: FeedRow; by: string | null } | null
}

const open = new Map<string, { editor: Editor; users: number; close: () => void }>()

/** The key's editor while the caller is there, and until a save of it is over: what it was made from is only here. */
export function useEditor(scope: string, key: string): Editor {
  const id = idOf(scope, key)
  let held = open.get(id)
  if (!held) {
    held = createRoot((close) => ({ editor: createEditor(scope, key, () => leave(mine)), users: 0, close }))
    open.set(id, held)
  }
  const mine = held
  const leave = (one: typeof mine) => {
    if (one.users || one.editor.saving()) return
    open.delete(id)
    one.close()
  }
  mine.users++
  onCleanup(() => {
    mine.users--
    leave(mine)
  })
  return mine.editor
}

/** `saved`: a save is over. */
function createEditor(scope: string, key: string, saved: () => void): Editor {
  const value = useKey(pages, () => ({ scope, key }))
  const { held } = value
  const kept = drafts.get(idOf(scope, key))
  const [base, setBase] = createSignal<Json | undefined>(kept?.base, { equals: false })
  const [mine, setMine] = createSignal<Json | undefined>(kept?.mine, { equals: false })
  const [text, setText] = createSignal(kept ? (kept.text ?? jsonText(kept.mine)) : '')
  const [textError, setTextError] = createSignal<string | null>(null)
  const [saving, setSaving] = createSignal(false)
  const [result, setResult] = createSignal<Notice | null>(null)
  const [question, setQuestion] = createSignal<Question | null>(null)
  /** How much of it came back with a save after it was deleted. */
  const [revived, setRevived] = createSignal<'part' | 'whole' | null>(kept?.revived ? 'part' : null)
  const dirty = createMemo(() => {
    const [was, is] = [base(), mine()]
    return was !== undefined && is !== undefined && !same(was, is)
  })
  const readText = (next: string) => {
    const read = readJson(next)
    const wide = 'value' in read && isWide(read.value)
    setText(next)
    setTextError(
      'why' in read
        ? `Not JSON yet: ${read.why}`
        : wide
          ? `Too many fields: at most ${count(MAX_FIELDS)} are edited here`
          : null,
    )
    return wide ? null : read
  }
  if (kept?.text !== undefined) readText(kept.text)

  /** Keeps what is not saved, for when the key is opened again. */
  const remember = () => {
    const [from, to] = untrack(() => [base(), mine()])
    if (from === undefined || to === undefined) return
    const unread = untrack(textError) !== null
    if (!unread && same(from, to)) return keep(scope, key, null)
    keep(scope, key, {
      base: from,
      mine: to,
      ...(unread ? { text: untrack(text) } : {}),
      ...(untrack(revived) === 'part' ? { revived: true } : {}),
    })
  }
  /** The person's value is now `next`. */
  const put = (next: Json) => {
    setMine(() => next)
    setText(jsonText(next))
    setTextError(null)
  }
  /** Starts over from `next`: no changes. */
  const adopt = (next: Json) =>
    batch(() => {
      setBase(() => next)
      put(next)
      setRevived(null)
      remember()
    })
  // What the store holds is what is on screen, until the person changes
  // something, and again once they took that back. Not while a save is out:
  // what is typed then is told from what that save was made from.
  createEffect(
    on([held, dirty, textError, saving], ([now, changed, unread, busy]) => {
      if (now.status !== 'ready' || changed || unread !== null || busy) return
      // Not when it is the same: the JSON being typed would lose its spaces.
      if (!same(now.value, untrack(base))) adopt(now.value)
    }),
  )

  const discard = () => {
    const now = held()
    const back = now.status === 'ready' ? now.value : base()
    const was = revived()
    setResult(null)
    setQuestion(null)
    if (back !== undefined) adopt(back)
    // Still there, and still not whole.
    setRevived(was)
  }

  /**
   * The store holds `now` after a save of `to`, made from `from`. What the
   * person did since stays: it goes on from what the store has where it was
   * written.
   */
  const goOn = (from: Json, to: Json, now: Json) => {
    setBase(() => withEach(from, editsOf(from, to), (path) => at(now, path)) as Json)
    remember()
  }
  const landed = (from: Json, to: Json, now: Json) => {
    value.show(now)
    setRevived(null)
    const current = mine()
    if (textError() === null && current !== undefined && same(current, to)) adopt(now)
    else goOn(from, to, now)
  }

  const revive = (left: Json, whole: Json) =>
    batch(() => {
      value.show(left)
      setBase(() => left)
      if (textError() === null) put(whole)
      setRevived('part')
      remember()
    })

  const settle = (saved: Saved, from: Json, to: Json) => {
    switch (saved.kind) {
      case 'saved':
        landed(from, to, saved.value)
        if (!saved.also.length) iii.ui.toast(saved.line, 'success')
        else {
          setResult({
            tone: 'warn',
            headline: `${saved.line}, but the store changed ${namesOf(saved.also)} too`,
            detail: 'Nobody asked for it: a store on Redis does this to empty lists and to very long numbers.',
            over: saved.also,
          })
        }
        break
      case 'nothing':
        landed(from, to, saved.value)
        iii.ui.toast('It already holds this')
        break
      case 'overwrote':
        landed(from, to, saved.value)
        setResult({
          tone: 'warn',
          headline: "Saved over somebody's change",
          detail: 'It landed at the same moment. What it was and what it is now:',
          over: saved.over,
        })
        break
      case 'revived':
        if (same(saved.value, saved.expected)) {
          landed(from, to, saved.value)
          setRevived('whole')
        } else {
          const now = mine() ?? to
          revive(saved.value, same(now, to) ? saved.expected : now)
        }
        break
      case 'partly':
        value.show(saved.value)
        goOn(from, to, saved.value)
        setResult({ tone: 'alert', headline: saved.line })
        break
      case 'conflict': {
        value.show(saved.value)
        // With what the person did since. Half a JSON asks nothing yet: the notice says what changed.
        const now = mine() ?? to
        const plan = textError() === null ? planSave(from, now, saved.value) : null
        if (plan?.kind !== 'conflict') break
        const all = withEach(saved.value, editsOf(from, now), (path) => at(now, path))
        // Too many to answer one by one: they are asked as one.
        const conflicts =
          plan.conflicts.length > MAX_ASKED
            ? [{ path: [], base: from, mine: all, theirs: saved.value }]
            : plan.conflicts
        setQuestion({ conflicts, current: saved.value, places: plan.conflicts.map((c) => c.path) })
        break
      }
      case 'gone':
        setResult({ tone: 'alert', headline: 'It is no longer there, so nothing was saved' })
        value.reload()
        break
      case 'refused':
        setResult({ tone: 'alert', headline: 'Nothing was saved', detail: saved.why })
        break
      case 'failed':
        setResult({ tone: 'alert', headline: 'Nothing is known to be saved', detail: saved.why })
        value.reload()
    }
  }

  const run = async () => {
    const [from, to] = [base(), mine()]
    if (from === undefined || to === undefined || saving() || textError() !== null) return
    setSaving(true)
    setResult(null)
    setQuestion(null)
    try {
      const done = await save(scope, key, from, to)
      batch(() => {
        settle(done, from, to)
        setSaving(false)
      })
    } finally {
      setSaving(false)
      saved()
    }
  }

  const writes = createMemo(() => {
    beat()
    held()
    return feed.ofKey(scope, key)
  })
  /** Whether what a change left at its `i`th place is there now. */
  const isLast = ({ change, order }: FeedRow, i: number): boolean => {
    if (order !== null && order === value.place()) return true
    const now = held()
    return now.status !== 'large' && stands(change, i, now.status === 'ready' ? now.value : undefined)
  }
  /** Who wrote those places last, as far as it was seen. */
  const writers = (places: readonly { path: Path }[]): string => {
    const found = new Set(
      places.map(({ path }) => {
        for (const row of writes()) {
          const i = row.change.paths.findIndex((changed) => meets(changed, path))
          if (i >= 0) return isLast(row, i) ? row.writer : null
          // It changed more than it says: maybe this one.
          if (row.change.more || row.change.cut) return null
        }
        return null
      }),
    )
    const known = [...found].filter((name) => name !== null)
    if (!known.length) return 'Somebody'
    return listed(found.has(null) ? [...known, 'somebody else'] : known)
  }

  /** What somebody else did while the person was editing. */
  const meanwhile = createMemo((): Notice | null => {
    const now = held()
    const [from, to] = [base(), mine()]
    const unread = textError() !== null
    if (!(dirty() || unread) || from === undefined || to === undefined || saving()) return null
    if (now.status === 'gone') {
      return {
        tone: 'alert',
        headline: 'It was deleted while you were editing',
        detail: 'Your value is still here. You can write it again.',
      }
    }
    if (now.status !== 'ready' || same(now.value, from)) return null
    const plan = planSave(from, to, now.value)
    if (plan.kind === 'conflict') {
      return {
        tone: 'warn',
        headline: `${writers(plan.conflicts)} just changed ${namesOf(plan.conflicts)}`,
        detail: 'You changed it too. Saving shows both before anything is written.',
      }
    }
    const mineAt = editsOf(from, to).map((path) => ({ path }))
    const equal = mineAt.filter(({ path }) => same(at(to, path), at(now.value, path)))
    const agreed = withEach(
      from,
      equal.map(({ path }) => path),
      (path) => at(now.value, path),
    )
    const others = editsOf(agreed, now.value).map((path) => ({ path }))
    if (equal.length) {
      return {
        tone: 'info',
        headline: `${writers(equal)} just made the same change to ${namesOf(equal)}`,
        detail: [
          equal.length === mineAt.length ? 'It already holds what you wrote.' : 'The rest of your changes is kept.',
          others.length ? `${writers(others)} also wrote ${namesOf(others)}, and that stays.` : '',
        ]
          .filter(Boolean)
          .join(' '),
      }
    }
    return {
      tone: 'info',
      headline: `${writers(others)} just wrote ${namesOf(others)}`,
      detail: unread
        ? 'It is not in the JSON you are writing. Saving keeps both, and asks where they meet.'
        : 'Your changes do not touch it, so both will be kept.',
    }
  })

  /** It came back with a save, and nobody wrote it since. */
  const back = createMemo((): Notice | null => {
    const now = held()
    if (revived() === null || now.status !== 'ready' || !same(now.value, base())) return null
    return {
      tone: 'alert',
      headline: 'It was deleted while it was being saved',
      detail:
        revived() === 'part'
          ? 'The save made it again, with only what was changed. Write the whole value, or remove it.'
          : 'The save made it again, whole. Remove it if it was meant to go.',
      revived: true,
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
      batch(() => {
        setResult(null)
        put(withValueAt(from, path, next))
        remember()
      })
    },
    text,
    textError,
    type(next) {
      if (mine() === undefined) return
      batch(() => {
        const read = readText(next)
        setResult(null)
        if (read && 'value' in read) setMine(() => read.value)
        remember()
      })
    },
    wide: createMemo(() => isWide(mine())),
    textEditable: () => (text().length <= MAX_TEXT || textError() !== null) && !hasUnsafeNumber(base()),
    discard,
    save: run,
    saving,
    notice: () => result() ?? back() ?? meanwhile(),
    question,
    async answer(keepMine) {
      const asked = question()
      const [from, to] = [base(), mine()]
      if (!asked || from === undefined || to === undefined) return
      const { conflicts, current, places } = asked
      const rest = editsOf(from, to).filter((path) => !places.some((place) => meets(path, place)))
      const picked = conflicts.filter((_, i) => keepMine[i])
      const next = withEach(
        withEach(current, rest, (path) => at(to, path)),
        picked.map((c) => c.path),
        (_, i) => picked[i].mine,
      )
      const wanted = next ?? null
      setQuestion(null)
      if (same(current, wanted)) {
        adopt(current)
        iii.ui.toast('Kept the other value')
        return
      }
      batch(() => {
        setBase(() => current)
        put(wanted)
        remember()
      })
      await run()
    },
    dismiss() {
      setQuestion(null)
      setResult(null)
    },
    async restore() {
      const to = mine()
      if (to === undefined || saving()) return
      setSaving(true)
      setResult(null)
      try {
        const why = await writeNew(scope, key, to)
        batch(() => {
          if (why) setResult({ tone: 'alert', headline: 'It was not written', detail: why })
          else {
            landed(to, to, to)
            iii.ui.toast('Written again', 'success')
          }
          setSaving(false)
        })
      } finally {
        setSaving(false)
        saved()
      }
    },
    revive: (left, whole) => revive(left, dirty() ? (mine() ?? whole) : whole),
    writes,
    last: createMemo(() => {
      const row = writes()[0]
      if (!row) return null
      return { row, by: row.writer && (row.change.paths.every((_, i) => isLast(row, i)) ? row.writer : 'somebody') }
    }),
  }
}

/**
 * The key was deleted while something wrote a part of it, and holds only
 * `left` of `whole`: its page opens on what to do about it.
 */
export function revive(scope: string, key: string, left: Json, whole: Json): void {
  const held = open.get(idOf(scope, key))
  if (held) held.editor.revive(left, whole)
  else keep(scope, key, { base: left, mine: whole, revived: true })
}

/** Writes a key that is not there; why it was not, in words, else null. */
export async function writeNew(scope: string, key: string, value: Json): Promise<string | null> {
  try {
    return (await inTurn(scope, key, () => state.create(scope, key, value)))
      ? null
      : `${scope} already has a key ${key}.`
  } catch (err) {
    return readable(err)
  }
}
