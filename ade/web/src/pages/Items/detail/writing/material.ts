/* What a text for a box is written from: one JSON object. Most of it is by
   other people, who could write anything there, so each part is a value of its
   own and only `my_words` is the person speaking now. What they said earlier is
   marked as theirs, by their account. Only what the page has read
   already goes in, and only what everybody can read who reads the box. */
import type {
  FilesAnswer,
  ItemAnswer,
  ItemText,
  Person,
  Talk,
} from '../../types'
import { lineWords } from '../files/lines'
import type { DraftComment } from '../files/review-drafts'
import { adfText } from '../readable-markdown'
import {
  conversations,
  foldedWhy,
  hiddenAs,
  isInternal,
  placeOf,
} from '../talk-order'
import { visibleMarkdown } from './visible'

export type WritingKind = 'issue' | 'pull-request' | 'comment' | 'review'

/** Of a longer one the worker cuts out the middle, so it never gets one. */
const WHOLE: Record<WritingKind, number> = {
  issue: 30_000,
  comment: 40_000,
  review: 40_000,
  'pull-request': 60_000,
}
const MOST = {
  title: 500,
  description: 10_000,
  conversation: 16_000,
  code: 6_000,
  files: 4_000,
  commits: 4_000,
  diff: 36_000,
}

const LEFT_OUT = '[…]'
const start = (text: string, most: number) =>
  text.length <= most ? text : `${text.slice(0, most)} ${LEFT_OUT}`

/** The words somebody sees: a comment in HTML could tell a model anything. */
function wordsOf(text: ItemText | null | undefined): string {
  if (!text) return ''
  const { markup, value } = text
  return (markup === 'adf' ? adfText(value) : visibleMarkdown(value)).trim()
}

interface Said {
  author: string
  text: string
  /** Where in the code. */
  on?: string
  /** The person said it, earlier. */
  mine?: true
}

/** The person's `id` at the service, where it is known. */
type Me = string | null | undefined
const isBy = (me: Me, who: Person | null | undefined) =>
  !!me && who?.id.toLowerCase() === me.toLowerCase()

/** What people said. `isTeams`: for a box that only the team can read too. */
function saidIn(talk: readonly Talk[], me: Me, isTeams = false): Said[] {
  return conversations(talk).flatMap((entry) =>
    [entry, ...(entry.replies ?? [])].flatMap((one): Said[] => {
      // Nobody should repeat in public what only the team may read.
      const isKept =
        !!hiddenAs(one) || (!isTeams && [one, entry].some(isInternal))
      const text = isKept ? '' : wordsOf(one.body)
      if (!text) return []
      const author = one.who?.name ?? 'Somebody'
      return [
        {
          author,
          text,
          ...(entry.on ? { on: placeOf(entry.on) } : {}),
          ...(isBy(me, one.who) ? { mine: true } : {}),
        },
      ]
    }),
  )
}

/** The newest of them, whole except for a single one that is too long. */
function newest(said: readonly Said[], most: number): Said[] {
  const kept: Said[] = []
  let left = most
  for (const one of [...said].reverse()) {
    const isFirst = kept.length === 0
    if (one.text.length > left && !isFirst) break
    kept.unshift({ ...one, text: start(one.text, left) })
    left -= one.text.length
  }
  return kept
}

export interface Own {
  text: string
  /**
   * The box began with a text that was there. Whoever wrote it first, others
   * can have changed it since, and bots do: none of it is the person speaking.
   */
  isRewrite?: boolean
}

type Parts = Record<string, unknown>
/** The person's words come last, where they can't be lost. */
const own = ({ text, isRewrite }: Own): Parts =>
  !text.trim() ? {} : isRewrite ? { current_text: text } : { my_words: text }

const about = ({ item, body }: ItemAnswer, me: Me, share: number): Parts => ({
  kind: item.kind,
  in: item.scope,
  title: start(item.title, MOST.title),
  state: item.state.name ?? item.state.category,
  description: start(wordsOf(body), MOST.description * share),
  ...(isBy(me, item.author) ? { description_is_mine: true } : {}),
})

const isSomething = (value: unknown) =>
  typeof value === 'string' || Array.isArray(value)
    ? value.length > 0
    : value !== null && value !== undefined

/**
 * As JSON that the worker takes whole. The others' words become shorter until
 * it fits, the person's never do.
 */
function fitted(kind: WritingKind, build: (share: number) => Parts): string {
  for (let share = 1; share > 0.01; share /= 2) {
    const parts = Object.entries(build(share))
    const text = JSON.stringify(
      Object.fromEntries(parts.filter(([, value]) => isSomething(value))),
    )
    if (text.length <= WHOLE[kind]) return text
  }
  throw new Error(
    'The text here is too long to be written anew. Nothing was sent to a model.',
  )
}

/** A comment on the whole item. What the page folds away is left out. */
export const forComment = (answer: ItemAnswer, text: Own, me?: Me): string =>
  fitted('comment', (share) => ({
    ...about(answer, me, share),
    conversation: newest(
      saidIn(
        answer.talk.filter((entry) => !foldedWhy(entry)),
        me,
      ),
      MOST.conversation * share,
    ),
    ...own(text),
  }))

/** An answer in a conversation: only that one goes along. */
export const forAnswer = (
  answer: ItemAnswer,
  thread: Talk,
  text: Own,
  me?: Me,
): string =>
  fitted('comment', (share) => ({
    ...about(answer, me, share),
    conversation: newest(
      saidIn([{ ...thread, kind: 'thread' }], me, isInternal(thread)),
      MOST.conversation * share,
    ),
    ...own(text),
  }))

export const forLines = (
  answer: ItemAnswer,
  { on, lines }: Pick<DraftComment, 'on' | 'lines'>,
  text: Own,
  me?: Me,
): string =>
  fitted('comment', (share) => ({
    ...about(answer, me, share),
    lines: {
      on: `${on.path}, ${lineWords(on)}`,
      code: start(lines ?? '', MOST.code * share),
    },
    ...own(text),
  }))

function namesOf(files: readonly FilesAnswer[], most: number): string[] {
  let left = most
  const names = files.flatMap((part) => part.files.map(({ path }) => path))
  const kept = names.filter((name) => {
    left -= name.length
    return left >= 0
  })
  return kept.length < names.length ? [...kept, LEFT_OUT] : kept
}

export const forReview = (
  answer: ItemAnswer,
  comments: readonly DraftComment[],
  files: readonly FilesAnswer[],
  { text }: Own,
  me?: Me,
): string =>
  fitted('review', (share) => {
    const verdict = text.trim()
    const lines = comments.map(({ on, body }) => ({
      on: `${on.path}, ${lineWords(on)}`,
      text: body,
    }))
    return {
      ...about(answer, me, share),
      files: namesOf(files, MOST.files * share),
      ...(verdict || lines.length > 0
        ? {
            my_words: {
              ...(verdict ? { verdict } : {}),
              ...(lines.length > 0 ? { comments_on_lines: lines } : {}),
            },
          }
        : {}),
    }
  })

export const forIssue = ({ item }: ItemAnswer, text: Own): string =>
  fitted('issue', () => ({
    kind: item.kind,
    in: item.scope,
    title: start(item.title, MOST.title),
    ...own(text),
  }))

export const forPullRequest = (
  { item, talk }: ItemAnswer,
  files: readonly FilesAnswer[],
  text: Own,
): string =>
  fitted('pull-request', (share) => {
    const commits = talk
      .filter(({ kind, hidden }) => kind === 'commit' && !hidden)
      .map(({ who, name, body }) => ({
        author: who?.name ?? 'Somebody',
        text: name?.trim() || wordsOf(body),
      }))
    const diff = files
      .flatMap((part) => part.files)
      .flatMap(({ path, patch }) => (patch ? [`--- ${path}\n${patch}`] : []))
      .join('\n')
    return {
      kind: item.kind,
      in: item.scope,
      title: start(item.title, MOST.title),
      commits: newest(commits, MOST.commits * share),
      files: namesOf(files, MOST.files * share),
      diff: start(diff, MOST.diff * share),
      ...own(text),
    }
  })

/** Only the description: the title has a box of its own. */
export function withoutTitle(text: string): string {
  const [, first = '', rest = ''] =
    /^([^\n]*)\n\s*\n([\s\S]*)$/.exec(text) ?? []
  return first && !/^(?:[#>*+-]|\d+\.)/.test(first) ? rest.trim() : text
}
