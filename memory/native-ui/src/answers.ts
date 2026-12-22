/** What the two answers to a question do, and what they are called once given: the page and the widget share them. */

import { iii } from '@iii-dev/native-ui'
import { forget, keepOne, right, type Saying, undo, type Written } from './actions'
import type { Memory } from './model/api'
import { type Question, settledBy } from './model/tidy'
import { memory } from './store'
import { keep } from './tidying'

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
      const given = await as(`Kept “${m.text}”`, (s) => keepOne(m, other, false, { ...s, undone }))
      if (given) keep(kept)
      return given && { ...given, kept }
    }
    return as(`Joined, said ${joined(m, other)} times now`, (s) => keepOne(m, other, true, s))
  }
  if (!yes) return as(q.kind === 'ending' ? 'Gone now' : 'Forgotten', (s) => forget(m, s))
  const said = q.kind === 'ending' ? 'Told for 7 more days' : q.kind === 'note' ? 'You said it is right' : 'Still true'
  return as(said, (s) => right(m, s))
}

const joined = (a: Memory, b: Memory): number => a.said + b.said

/** Takes an answer back; false when it could not be. */
export async function takeBack(q: Question, given: Answer): Promise<boolean> {
  if (given.changes && !(await undo(given.changes))) return false
  keep(given.kept ?? [q.id], false)
  return true
}
