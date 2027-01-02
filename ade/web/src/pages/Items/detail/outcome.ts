import { refusal } from '@/lib/merge-button'
import { gotNoAnswer, problemOf } from '../api/calls'
import type { ItemAction, ItemAnswer, ItemText, Problem } from '../types'
import { findAction, isQueued, wordsOf } from './allowed-actions'
import {
  descriptionField,
  editableText,
  editOf,
  textField,
  titleField,
} from './files/actions'
import {
  areNew,
  type Before,
  beforeOf,
  said,
  saidWith,
  text,
} from './said-since'

export interface Outcome {
  /** `unsure`: no answer came, and the item doesn't show it. */
  became: 'done' | 'moved' | 'unsure' | 'refused'
  text: string
  problem?: Problem
  /** What became of the words that went along. */
  note?: 'posted' | 'missing' | 'unknown'
}

/** Whether a text says these words now; `null` where it can't be compared. */
function says(
  there: ItemText | null | undefined,
  edit: ItemAction | undefined,
  field: string,
  words: unknown,
): boolean | null {
  const now =
    !there || there.markup === 'markdown'
      ? there?.value
      : editableText(there, edit, field)
  if (there && now === undefined) return null
  return now?.trim() === text(words)
}

/** Whether the item shows it now; `null` when it can't be told from it. */
export function showsIt(
  whole: ItemAction,
  extra: Record<string, unknown>,
  before: Before,
  after: ItemAnswer,
  /** The entry of the conversation it was about. */
  about: string | undefined,
  me: string | null | undefined,
  sentAt: number,
): boolean | null {
  const { action, input } = whole
  const { category } = after.item.state
  const entry = said(after.talk).find(({ id }) => id === about)
  const isSame = (one: ItemAction) => one.action === action
  switch (action) {
    case 'close':
      return category === 'closed' || category === 'merged'
    case 'reopen':
      return category === 'open' || category === 'draft'
    case 'ready':
      return category === 'open'
    case 'draft':
      return category === 'draft'
    case 'merge':
      return category === 'merged' || isQueued(after)
    case 'auto_merge':
      return category === 'merged' || mergesLater(after)
    case 'stop_auto_merge':
    case 'leave_queue':
      // Merged, it offers neither, and neither was done.
      return category !== 'merged' && !after.can.some(isSame)
    case 'delete_branch':
    case 'unapprove':
      return !after.can.some(isSame)
    case 'update_branch':
      return after.item.branch?.head_sha !== before.head
    case 'comment':
    case 'review': {
      const words = saidWith(whole, extra)
      return words.length > 0
        ? areNew(words, before, after, me, about, sentAt)
        : null
    }
    case 'approve': {
      return beforeOf(after).approved && !before.approved ? true : null
    }
    case 'edit': {
      const field = textField(whole)
      if (about)
        return says(
          entry?.body,
          findAction(entry?.can, 'edit'),
          field,
          extra[field],
        )
      const title = extra[titleField(whole) ?? 'title']
      if (title !== undefined && after.item.title !== text(title)) return false
      const own = descriptionField(whole) ?? 'body'
      return extra[own] === undefined
        ? true
        : says(after.body, editOf(after.can, 'text'), own, extra[own])
    }
    case 'resolve': {
      const thread = after.talk.find(({ id }) => id === about)
      // GitLab's name for it is `resolve`. On a thread, missing means false.
      const wanted = input.resolved ?? input.resolve
      return thread && typeof wanted === 'boolean'
        ? !!thread.resolved === wanted
        : null
    }
    case 'delete':
      // An older one may only have left the newest part.
      return entry ? false : null
    default:
      return null
  }
}

const mergesLater = (answer: ItemAnswer) =>
  isQueued(answer) ||
  !!answer.item.merge?.auto ||
  !!findAction(answer.can, 'stop_auto_merge')

/** A merge can end in three ways, and the service says "done" to each. */
function doneWords(action: ItemAction, after: ItemAnswer | null): string {
  if (action.action !== 'merge' && action.action !== 'auto_merge')
    return wordsOf(action).done
  if (after?.item.state.category === 'merged') return 'It is merged.'
  if (after && isQueued(after)) return 'It is in the merge queue.'
  if (after && mergesLater(after)) return 'Auto-merge is on.'
  return `The service took it. ${
    action.action === 'merge'
      ? 'It doesn’t show as merged here yet.'
      : 'That auto-merge is on doesn’t show here yet.'
  }`
}

const REFUSED: Record<string, Parameters<typeof refusal>[0]> = {
  merge: 'merge',
  auto_merge: 'turn-on-auto-merge',
  stop_auto_merge: 'turn-off-auto-merge',
}

interface WriteAnswer {
  /** A sentence for the person, though it ended well. Something else has the
   * same name where the service answers with the comment itself. */
  note?: unknown
  /** It was so already; a comment sent along isn't there. */
  unchanged?: boolean | null
}

/** There now: what was written for it can go from its box. */
export const isThere = ({ became, note }: Outcome) =>
  note === 'posted' || (became === 'done' && note === undefined)

/**
 * What became of a write, from its failure and from the item as it is now.
 * A write is never done twice, so this has to be plain about what isn't known.
 */
export function outcomeOf({
  action,
  extra,
  before,
  after,
  failure,
  said,
  about,
  me,
  at,
}: {
  action: ItemAction
  extra: Record<string, unknown>
  before: Before
  /** `null` when it couldn't be read again. */
  after: ItemAnswer | null
  failure: unknown
  /** What the function answered. */
  said?: unknown
  about?: string
  /** The person's `id` at the service. */
  me?: string | null
  /** When it was sent. */
  at: number
}): Outcome {
  const { label } = wordsOf(action)
  const done = doneWords(action, after)
  if (failure === null) {
    const { unchanged, ...answer } = (said ?? {}) as WriteAnswer
    const note = typeof answer.note === 'string' ? answer.note : ''
    if (!note && !unchanged) return { became: 'done', text: done }
    // A `note` alone says it ended well: a step that failed is `half_done`.
    const isMissing = unchanged === true && saidWith(action, extra).length > 0
    return {
      became: 'done',
      text: [
        unchanged ? 'Nothing had to be changed.' : done,
        note,
        isMissing ? 'What you wrote was not sent.' : '',
      ]
        .filter(Boolean)
        .join(' '),
      ...(isMissing ? { note: 'missing' as const } : {}),
    }
  }
  const problem = problemOf(failure)
  const isLost = gotNoAnswer(failure)
  // It says why, though not that nothing was done.
  const isUnclear = problem.code === 'unclear'
  const failed = `“${label}” failed: ${problem.message}${/[.!?…]$/.test(problem.message) ? '' : '.'}`
  const isHalf = problem.code === 'half_done'
  const isWords = action.action === 'comment' || action.action === 'review'
  // Words that were refused aren't there, whoever says the same by chance.
  const shows =
    after && (isLost || isHalf || !isWords)
      ? showsIt(action, extra, before, after, about, me, at)
      : null
  const sent = saidWith(action, extra)
  const words = isWords ? [] : sent
  if (after && shows !== null && words.length > 0) {
    const posted = areNew(words, before, after, me, about, at)
    // A service does the one before the other: the words may only be late.
    if (shows && !posted && (isLost || isHalf))
      return {
        became: 'unsure',
        text: `${done} Your comment doesn't show here yet. Look again before you send it once more.${isLost && !isUnclear ? '' : ` ${problem.message}`}`,
        problem,
        note: 'unknown',
      }
    if (shows && !posted)
      return {
        became: 'done',
        text:
          posted === false
            ? `${done} But the comment isn't there: ${problem.message}`
            : `${done} Whether your comment is there can't be told. Look before you send it again.`,
        problem,
        note: posted === false ? 'missing' : 'unknown',
      }
    // It broke in the second step, and that went well all the same.
    if (shows && posted && isHalf)
      return { became: 'done', text: done, note: 'posted' }
    if (!shows && posted && !isLost)
      return {
        became: 'refused',
        text: `The comment is posted, but “${label}” wasn't done: ${problem.message}`,
        problem,
        note: 'posted',
      }
  }
  // The action itself doesn't show, or can't be told, but the words are there:
  // they don't go out again.
  if (
    after &&
    !shows &&
    words.length > 0 &&
    (isHalf || isLost) &&
    areNew(words, before, after, me, about, at)
  )
    return {
      became: isHalf ? 'refused' : 'unsure',
      text: isHalf
        ? `The comment is posted, but “${label}” wasn't done: ${problem.message}`
        : `The comment is posted. ${isUnclear ? `${failed} It may have been done all the same.` : `“${label}” may have been done too: no answer came.`} Look again before you repeat it.`,
      problem,
      note: 'posted',
    }
  if (problem.code === 'head_moved')
    return {
      became: 'moved',
      text: 'New commits arrived, so nothing was done. Load them, then decide again.',
      problem,
    }
  if (problem.code === 'base_moved')
    return {
      became: 'moved',
      text: 'It goes into another branch now, so nothing was done. Look at it, then decide again.',
      problem,
    }
  // The worker's words are for whoever calls it, not for whoever typed.
  if (problem.code === 'changed') {
    if (shows) return { became: 'done', text: 'It says that already.' }
    const [kept, unread] =
      action.action === 'edit'
        ? [
            'yours was not saved. It is still here.',
            "yours was not saved. It is still here. What it says now couldn't be read: refresh first.",
          ]
        : [
            'nothing was done. Look at it, then decide again.',
            "nothing was done. It couldn't be read again. Refresh first.",
          ]
    return {
      became: 'refused',
      text: `This text has changed meanwhile, so ${after ? kept : unread}`,
      problem,
    }
  }
  if (isHalf && sent.length > 0 && !(isWords && shows))
    return {
      became: 'unsure',
      text: `Only a part of it was done: ${problem.message} Whether your comment is there isn't known. Look before you send it again.`,
      problem,
      note: 'unknown',
    }
  if (isHalf)
    return {
      became: 'refused',
      text: `Only a part of it was done: ${problem.message}`,
      problem,
      // Its words are there: they don't go out again.
      ...(isWords && shows ? { note: 'posted' as const } : {}),
    }
  const isMerged = after?.item.state.category === 'merged'
  if (
    isMerged &&
    (action.action === 'leave_queue' || action.action === 'stop_auto_merge')
  )
    return {
      became: 'refused',
      text: `“${label}” came too late: it is merged.`,
      problem,
    }
  if (isUnclear)
    return shows
      ? { became: 'done', text: `${done} But: ${problem.message}`, problem }
      : {
          became: 'unsure',
          text: after
            ? `${failed} It doesn't show here, but it may have been done all the same. Look again before you repeat it.`
            : `${failed} It may have been done all the same, and it couldn't be read again. Look before you repeat it.`,
          problem,
        }
  if (isLost)
    return shows
      ? { became: 'done', text: `${done} The answer got lost on the way.` }
      : {
          became: 'unsure',
          text: after
            ? `“${label}” may have been done: no answer came. It doesn't show here yet. Look again before you repeat it.`
            : `“${label}” may have been done: no answer came, and it couldn't be read again. Look before you repeat it.`,
          problem,
        }
  if (shows)
    return { became: 'done', text: `${done} But: ${problem.message}`, problem }
  return {
    became: 'refused',
    text:
      problem.code === 'forbidden'
        ? `This account may not do that. ${problem.message}`
        : `“${label}” wasn't done: ${
            REFUSED[action.action]
              ? refusal(REFUSED[action.action], problem.message)
              : problem.message
          }`,
    problem,
  }
}
