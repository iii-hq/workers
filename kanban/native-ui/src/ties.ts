/**
 * What comes after what: shown on a ticket, and never in its way. A card says which tickets it comes after as they were
 * when it was read; what is heard of one of them is said there too. Pure: no `iii`.
 */

import type { Summary } from './api'
import { listed } from './format'
import { alike, each, str } from './read'
import { isOpen, STAGES, type Stage } from './stages'

/** A ticket another one comes after, or one that comes after it. */
export interface Tie {
  id: string
  key: string
  title: string
  /** Nobody waits for it any more: it is done, or canceled. */
  done: boolean
  /** What its column stands for; null where the worker doesn't say, as on a card. */
  stage: Stage | null
}

export const tiesOf = (v: unknown): Tie[] =>
  each(v, (raw) =>
    typeof raw.id === 'string' && raw.id && str(raw.key)
      ? {
          id: raw.id,
          key: str(raw.key),
          title: str(raw.title),
          done: raw.done === true,
          stage: STAGES.find((s) => s === raw.stage) ?? null,
        }
      : null,
  )

/** A ticket as a tie of another. Until the columns are read nothing says what its own stands for: `said` stands. */
export function tieOf(
  t: Pick<Summary, 'id' | 'key' | 'title' | 'status'>,
  stages: ReadonlyMap<string, Stage>,
  said?: Tie,
): Tie {
  const stage = stages.get(t.status)
  const { done, stage: was } = stage
    ? { done: !isOpen(stage), stage }
    : { done: !!said?.done, stage: said?.stage ?? null }
  return { id: t.id, key: t.key, title: t.title, done, stage: was }
}

/** `After KAN-58`, `After KAN-70 and KAN-72`, `After KAN-70 and 2 more`: the ones that aren't over; nothing with none. */
export function afterWords(after: readonly Tie[]): string {
  const keys = after.filter((t) => !t.done).map((t) => t.key)
  return keys.length ? `After ${keys.length > 2 ? `${keys[0]} and ${keys.length - 1} more` : listed(keys)}` : ''
}

type After = Pick<Summary, 'after' | 'after_ids'>

/** A ticket with what it comes after as `now` says each of them is; the very same one when that is nothing new. */
export function withAfter<T extends After>(t: T, now: (id: string, said: Tie | undefined) => Tie | undefined): T {
  if (!t.after_ids.length) return t
  const said = new Map(t.after.map((x) => [x.id, x]))
  const after = t.after_ids.flatMap((id) => now(id, said.get(id)) ?? [])
  return alike(after, t.after) ? t : { ...t, after }
}

/** The same once `s` changed: deleted, it is as if it weren't there, and it is again when it is restored. */
export const heardOf = <T extends After>(t: T, s: Summary, stages: ReadonlyMap<string, Stage>): T =>
  t.after_ids.includes(s.id)
    ? withAfter(t, (id, said) => (id !== s.id ? said : s.deleted_at ? undefined : tieOf(s, stages, said)))
    : t
