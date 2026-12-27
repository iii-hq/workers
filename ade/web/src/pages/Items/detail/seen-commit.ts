import { useState } from 'react'
import type { ItemAction, ItemAnswer } from '../types'

/** What a push, or another base, does to what the person has read. */
export function movedTo(
  seen: ItemAnswer,
  latest: ItemAnswer,
): 'head' | 'base' | null {
  const before = seen.item.branch
  const now = latest.item.branch
  if (!before || !now) return null
  if (before.head_sha !== now.head_sha) return 'head'
  return before.base === now.base ? null : 'base'
}

/** An `edit` is about no commit, also when the text it carries names one. */
const names = (action: ItemAction, sha: string) =>
  action.action !== 'edit' && JSON.stringify(action.input).includes(sha)

/** The same action in another reading, whatever commit it is for. */
function actionKey(action: ItemAction, headSha?: string): string {
  const input = JSON.stringify(action.input)
  return `${action.action} ${headSha ? input.replaceAll(headSha, '') : input}`
}

/**
 * A choice can name the commit by itself, as a review that approves does. One
 * for a commit nobody has seen becomes the one that was seen, or goes.
 */
function seenChoices(
  action: ItemAction,
  before: ItemAction | undefined,
  head: string,
): ItemAction {
  if (!action.choices) return action
  const choices = action.choices.flatMap((choice) => {
    if (!JSON.stringify(choice.input ?? null).includes(head)) return [choice]
    const same = before?.choices?.find(({ id }) => id === choice.id)
    return same ? [{ ...choice, input: same.input }] : []
  })
  return { ...action, choices }
}

/**
 * The newest answer with the commit the person has seen: the code, its checks
 * and what an action is about stay, what people wrote goes on. An action for
 * the new commit isn't there before that is loaded.
 */
export function keepSeen(seen: ItemAnswer, latest: ItemAnswer): ItemAnswer {
  const head = latest.item.branch?.head_sha ?? ''
  const seenHead = seen.item.branch?.head_sha
  return {
    ...latest,
    item: {
      ...latest.item,
      branch: seen.item.branch,
      checks: seen.item.checks,
      size: seen.item.size,
      // A push turns auto-merge off, or takes it out of a queue: that is now.
      merge:
        seen.item.merge && latest.item.merge
          ? { ...latest.item.merge, state: seen.item.merge.state }
          : seen.item.merge,
    },
    checks: seen.checks,
    can: latest.can.flatMap((action) => {
      const key = actionKey(action, head)
      const before = seen.can.find(
        (candidate) => actionKey(candidate, seenHead) === key,
      )
      const mine = seenChoices(action, before, head)
      if (!names(action, head)) return [mine]
      return before ? [{ ...mine, input: before.input, also: before.also }] : []
    }),
  }
}

export interface Seen {
  answer: ItemAnswer | undefined
  /** Something newer waits until the person loads it. */
  moved: 'head' | 'base' | null
  load: () => void
}

/** Holds the commit on the screen until the person loads the newer one. */
export function useSeenCommit(latest: ItemAnswer | undefined): Seen {
  const [seen, setSeen] = useState(latest)
  const moved = seen && latest ? movedTo(seen, latest) : null
  if (latest && !moved && seen !== latest) setSeen(latest)
  return {
    answer: seen && latest && moved ? keepSeen(seen, latest) : latest,
    moved,
    load: () => setSeen(latest),
  }
}
