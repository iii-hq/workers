/** What the two answers to a question do, and what they are called once given: the page and the widget share them. */

import { batch, createSignal, iii, untrack } from '@iii-dev/native-ui'
import { forget, keepOne, right, type Saying, undo, type Written } from './actions'
import { useKeptAll, useShown } from './hand'
import { type Question, settledBy } from './model/tidy'
import { isOurs, mark, memory } from './store'
import { keep, useQuestions } from './tidying'

export interface Answer {
  /** `Kept “Postgres is backed up every 6 hours.”` */
  said: string
  /** What it wrote, to take back; null: it only stopped asking. */
  changes: readonly Written[] | null
  /** The other questions it settled. */
  kept?: readonly string[]
}

/** Both are true, both stay, or it goes: a question answered with nothing to write. */
function stopAsking(q: Question, said: string, say: Saying): Answer {
  keep([q.id])
  void iii.ui.toast(said, { kind: 'success', action: 'Undo' }).then((back) => {
    if (!back) return
    keep([q.id], false)
    say.undone?.()
  })
  return { said, changes: null }
}

/** Answers a question about the memories it names; null when nothing was written. */
export async function answer(q: Question, yes: boolean, pick: number, say: Saying = {}): Promise<Answer | null> {
  const ms = q.keys.map((key) => memory(key))
  const m = ms[pick] ?? ms[0]
  const other = ms[pick === 0 ? 1 : 0] ?? null
  if (!m) return null
  const as = async (said: string, act: (saying: Saying) => Promise<Written[] | null>): Promise<Answer | null> => {
    const changes = await act({ ...say, said })
    return changes && { said, changes }
  }
  if (q.kind === 'two' || q.kind === 'twice') {
    if (!yes) return stopAsking(q, 'Kept both', say)
    if (!other) return null
    if (q.kind === 'two') {
      const kept = settledBy(m.key)
      const undone = () => {
        keep(kept, false)
        say.undone?.()
      }
      const given = await keepOne(m, other, false, { ...say, said: `Kept “${m.text}”`, undone })
      if (given) keep(kept)
      return given && { ...given, kept }
    }
    return keepOne(m, other, true, { ...say, said: (stays) => `Joined, said ${stays.said} times now` })
  }
  if (!yes) return as(q.kind === 'ending' ? 'Gone now' : 'Forgotten', (s) => forget(m, s))
  const said = q.kind === 'ending' ? 'Told for 7 more days' : q.kind === 'note' ? 'You said it is right' : 'Still true'
  return as(said, (s) => right(m, s))
}

/** Takes an answer back; false when it could not be. */
export async function takeBack(q: Question, given: Answer): Promise<boolean> {
  if (given.changes && !(await undo(given.changes))) return false
  keep(given.kept ?? [q.id], false)
  return true
}

/**
 * The question in front of the person. It stays until they move on, whatever
 * comes, goes or is answered elsewhere: then that is said, and it is read
 * before it can be answered.
 */
export function useTurn() {
  const { all } = useQuestions()
  const [q, setQ] = createSignal<Question | null>(null)
  /** Its memories as they were when it was asked. */
  const [as, setAs] = createSignal<readonly string[]>([])
  const [giving, setGiving] = createSignal(false)
  const kept = useKeptAll(() => q()?.keys ?? [])
  const shown = useShown(kept)
  const asked = () => all().find((x) => x.id === q()?.id) ?? null
  const go = (to: Question | null) =>
    batch(() => {
      setQ(to)
      setAs(untrack(kept).map(mark))
      shown.got()
      setGiving(false)
    })
  /** It is asked no more, as something was done to one of its memories: here, or by somebody else. */
  const over = (here: boolean) => {
    const changed = kept().filter((m) => !as().includes(mark(m)))
    return !giving() && changed.length > 0 && !asked() && changed.every(isOurs) === here
  }
  return {
    q,
    go,
    /** The person answered it on another page. */
    answered: () => over(true),
    news: () => (giving() ? null : (shown.news() ?? (over(false) ? 'It changed meanwhile' : null))),
    /** Read: it is asked as it is now, or no more, and then there is `next`. */
    got: (next: () => Question | null) => go(kept().some((m) => m.gone !== null) ? next() : (asked() ?? next())),
    /** What a tap on it is about. */
    about: () => `${q()?.id} ${kept().map(mark)}`,
    give: async (yes: boolean, pick: number, say: Saying = {}): Promise<Answer | null> => {
      const now = q()
      if (!now) return null
      setGiving(true)
      const given = await answer(now, yes, pick, say)
      if (!given) setGiving(false)
      return given
    },
  }
}
