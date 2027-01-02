import type {
  ItemAction,
  ItemAnswer,
  ItemText,
  LineComment,
  OnLines,
  Talk,
  TalkReply,
} from '../types'
import { textField } from './files/actions'

/** The field for a comment that goes along with another action. */
export const NOTE = 'comment'

/** What has to be known of an item from before a write to it. */
export interface Before {
  read_at: string
  /** The entries that were there, and when somebody last said something. */
  said: string[]
  newest: string
  /** What wasn't there to be read. */
  missing: string[]
  head?: string
  approved: boolean
}

export const text = (value: unknown) =>
  typeof value === 'string' ? value.trim() : ''

export const said = (talk: readonly Talk[]) =>
  talk.flatMap((entry) => [entry, ...(entry.replies ?? [])])

const isLines = (value: unknown): value is LineComment[] =>
  Array.isArray(value) && value.some((one) => one?.on && one.body)

const missingIn = ({ late, unread }: ItemAnswer) => [
  ...unread,
  ...(late ? ['late'] : []),
]

/** Not a commit: its time is the clock of whoever made it. */
const isSaid = (one: Talk | TalkReply) =>
  !('kind' in one) || (one.kind !== 'commit' && one.kind !== 'event')

export function beforeOf(answer: ItemAnswer): Before {
  const entries = said(answer.talk)
  return {
    read_at: answer.read_at,
    said: entries.map(({ id }) => id),
    newest: entries
      .filter(isSaid)
      .reduce((last, { at }) => (at > last ? at : last), ''),
    missing: missingIn(answer),
    head: answer.item.branch?.head_sha,
    approved: answer.can.some(({ action }) => action === 'unapprove'),
  }
}

const ownField = (action: ItemAction) =>
  ['comment', 'review', 'approve'].includes(action.action)
    ? textField(action)
    : NOTE

/** The same write, without what `saidWith` finds in it. */
export const withoutWords = (
  action: ItemAction,
  extra: Record<string, unknown>,
): Record<string, unknown> => ({
  ...Object.fromEntries(
    Object.entries(extra).filter(([, value]) => !isLines(value)),
  ),
  [ownField(action)]: '',
})

/** Everything a write says to others: its own words, and those on lines. */
export function saidWith(
  action: ItemAction,
  extra: Record<string, unknown>,
): { body: string; on?: OnLines }[] {
  const own = text(extra[ownField(action)])
  const on = Object.values(extra).find(
    (value): value is OnLines =>
      !!value && typeof value === 'object' && 'path' in value,
  )
  return [
    ...(own ? [{ body: own, on }] : []),
    ...Object.values(extra)
      .filter(isLines)
      .flat()
      .map((line) => ({ body: line.body.trim(), on: line.on })),
  ]
}

/** On the same line, or neither of them on any. A push moves the lines. */
function isAt(one: OnLines | undefined, other: OnLines | null | undefined) {
  if (!one || !other) return !one && !other
  if (other.path !== one.path) return false
  if (other.head_sha !== one.head_sha) return true
  return other.new_line == null || one.new_line == null
    ? other.old_line === one.old_line
    : other.new_line === one.new_line
}

/** A service gives only the start of a very long one. */
const isText = (one: ItemText | null | undefined, words: string) => {
  const there = one?.value.trim()
  if (!there) return false
  return (
    there === words ||
    (!!one?.cut && words.startsWith(there.replace(/…$/, '').trim()))
  )
}

/** For the clocks of this device and of the service. */
const A_MINUTE = 60_000

/**
 * Whether all of it is there since, said by this person; `null` when that
 * can't be told. Each new entry counts for one of the words only, and only
 * where it was said: an answer in its thread, a comment on its line.
 */
export function areNew(
  words: readonly { body: string; on?: OnLines }[],
  before: Before,
  after: ItemAnswer,
  me: string | null | undefined,
  about: string | undefined,
  sentAt: number,
): boolean | null {
  const known = new Set(before.said)
  const thread = after.talk.find(({ id }) => id === about)
  // It stands in a part that isn't here.
  if (about && !thread) return null
  const there: readonly (Talk | TalkReply)[] = thread
    ? (thread.replies ?? [])
    : after.talk
  const isMine = ({ who }: Talk | TalkReply) =>
    !me || !who || who.id.toLowerCase() === me.toLowerCase()
  const onLines = !!about || words.some(({ on }) => on)
  const isWhole = (missing: readonly string[]) =>
    !missing.some(
      (part) =>
        part === 'late' ||
        part === 'comments' ||
        (part === 'threads' && onLines),
    )
  // An older one may only have come back into the part that is here. Where not
  // all was known before, it has to be from after this was sent.
  const from = Math.max(
    Date.parse(before.newest) || 0,
    isWhole(before.missing) ? 0 : sentAt - A_MINUTE,
  )
  const left = there.filter(
    (one) => !known.has(one.id) && Date.parse(one.at) >= from && isMine(one),
  )
  const all = words.every(({ body, on }) => {
    const at = left.findIndex(
      (one) =>
        isText(one.body, body) &&
        (thread || isAt(on, 'on' in one ? one.on : null)),
    )
    if (at < 0) return false
    left.splice(at, 1)
    return true
  })
  // Without a name anybody could have said it.
  if (all) return me ? true : null
  const canCompare = left.every(
    ({ body }) => !body || (body.markup === 'markdown' && !body.cut),
  )
  return isWhole(missingIn(after)) && !thread?.more && canCompare ? false : null
}
