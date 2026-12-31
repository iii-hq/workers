import {
  autoMergeLabel,
  type MergeFacts,
  mainButton,
  queueLabel,
} from '@/lib/merge-button'
import { isQueued as hasQueue } from '../list/rows'
import type { ItemAction, ItemAnswer, NamedValue, Need } from '../types'
import { summarizeChecks } from './checks'

export const findAction = (
  can: readonly ItemAction[] | null | undefined,
  name: string,
): ItemAction | undefined => can?.find(({ action }) => action === name)

interface Words {
  label: string
  /** Said once it is so. */
  done: string
  danger?: boolean
}

const WORDS: Record<string, Words> = {
  ready: { label: 'Ready for review', done: 'It is ready for review.' },
  draft: { label: 'Convert to draft', done: 'It is a draft now.' },
  update_branch: {
    label: 'Update branch',
    done: 'The branch is being updated.',
  },
  merge: { label: 'Merge', done: 'It is merged.' },
  auto_merge: { label: 'Auto-merge', done: 'Auto-merge is on.' },
  revert: {
    label: 'Revert',
    done: 'A pull request that takes it back is open.',
  },
  stop_auto_merge: {
    label: 'Turn off auto-merge',
    done: 'Auto-merge is off.',
  },
  leave_queue: {
    label: 'Remove from the queue',
    done: 'It left the merge queue.',
  },
  move: { label: 'Move to…', done: 'It was moved.' },
  rerun: { label: 'Run failed checks again', done: 'The checks run again.' },
  rerun_check: {
    label: 'Run this check again',
    done: 'The check runs again.',
  },
  unapprove: {
    label: 'Take back my approval',
    done: 'Your approval is taken back.',
  },
  close: { label: 'Close', done: 'It is closed.', danger: true },
  reopen: { label: 'Reopen', done: 'It is open again.' },
  delete_branch: {
    label: 'Delete branch',
    done: 'The branch is deleted.',
    danger: true,
  },
  comment: { label: 'Comment', done: 'The comment is posted.' },
  review: { label: 'Submit review', done: 'The review is sent.' },
  approve: { label: 'Approve', done: 'You approved it.' },
  edit: { label: 'Save', done: 'It is saved.' },
  labels: { label: 'Change labels', done: 'The labels are changed.' },
  assignees: { label: 'Change assignees', done: 'The assignees are changed.' },
  reviewers: { label: 'Request a review', done: 'The reviewers are changed.' },
  milestone: { label: 'Change milestone', done: 'The milestone is changed.' },
  resolve: { label: 'Resolve', done: 'The conversation is updated.' },
  delete: { label: 'Delete', done: 'It is deleted.', danger: true },
}

export function wordsOf({ action }: Pick<ItemAction, 'action'>): Words {
  const name = action.replaceAll('_', ' ')
  return (
    WORDS[action] ?? {
      label: name.charAt(0).toUpperCase() + name.slice(1),
      done: 'It is done.',
    }
  )
}

/** Asked first, or something to fill in, or not known here. */
export const opensDialog = (action: ItemAction): boolean =>
  action.asks ||
  !WORDS[action.action] ||
  !!wordsOf(action).danger ||
  !!action.also?.length ||
  !!action.needs?.length ||
  !!action.choices?.length

/**
 * They have a place of their own (merging in `merging.tsx`); reactions aren't
 * offered yet, and watching is a chat's.
 */
const ELSEWHERE = new Set([
  'comment',
  'review',
  'approve',
  'edit',
  'labels',
  'assignees',
  'reviewers',
  'milestone',
  'react',
  'watch',
  'merge',
  'auto_merge',
  'stop_auto_merge',
  'leave_queue',
])

/** T3's order of the menu, with a line between the groups. */
const GROUPS = [
  ['ready', 'draft'],
  ['update_branch', 'move'],
  ['rerun', 'unapprove'],
  ['close', 'reopen'],
  ['revert', 'delete_branch'],
]

export function menuGroups(answer: ItemAnswer): ItemAction[][] {
  const primary = primaryOf(answer)
  const rest = answer.can.filter(
    (action) =>
      !ELSEWHERE.has(action.action) &&
      !(primary?.kind === 'action' && primary.action === action),
  )
  const known = GROUPS.map((names) =>
    names.flatMap((name) => rest.filter(({ action }) => action === name)),
  )
  const other = rest.filter(
    ({ action }) => !GROUPS.some((names) => names.includes(action)),
  )
  return [other, ...known].filter((group) => group.length > 0)
}

export type Primary =
  | { kind: 'state' }
  | { kind: 'action'; action: ItemAction }
  | { kind: 'conflicts' }
  /** It goes in by itself (`waitLabel`). */
  | { kind: 'waits' }
  | { kind: 'merge'; does: 'merge' | 'turn-on-auto-merge'; action: ItemAction }

const CHECKS = {
  passed: 'passing',
  running: 'pending',
  waiting: 'pending',
  failed: 'failing',
} as const

/** The ways this repository lets it in. */
export const methodsOf = (action: ItemAction | undefined): string[] =>
  action?.choices?.map(({ id }) => id) ??
  action?.needs
    ?.find(({ field }) => field === 'method')
    ?.values?.filter((one) => typeof one === 'string') ??
  []

/** What else a merge asks, such as whether its branch is deleted. */
export const mergeSwitches = (action: ItemAction | undefined): Need[] =>
  action?.needs?.filter(({ of, values }) => of === 'boolean' && !values) ?? []

/** Why an answer can't be written in place: it needs more than its words. */
export const whyNotHere = (action: ItemAction): string | undefined =>
  action.blocked?.why ??
  (action.needs?.some((need) => need.required && answersOf(need))
    ? 'It asks who reads it. Answer it on the service.'
    : undefined)

/** The answers of a question; `null` for any other field. */
export const answersOf = ({ values }: Need): NamedValue[] | null => {
  const named = values?.filter((one) => typeof one === 'object') ?? []
  return named.length > 0 ? named : null
}

/** GitHub takes a method by its name, GitLab as fields of its own. */
export const mergeInput = (
  action: ItemAction,
  method: string,
  on: readonly string[],
): Record<string, unknown> => ({
  ...(action.choices?.find(({ id }) => id === method)?.input ?? { method }),
  // Said either way: nothing is taken for a yes.
  ...Object.fromEntries(
    mergeSwitches(action).map(({ field }) => [field, on.includes(field)]),
  ),
})

/** `waiting` alone is also said of one whose checks still run. */
export const isQueued = ({ item, can }: ItemAnswer) =>
  hasQueue(item) || !!findAction(can, 'leave_queue')

/** What the shared button goes by, from what the worker says can be done. */
export function mergeFacts(answer: ItemAnswer): MergeFacts {
  const { item, can, checks, unread } = answer
  const has = (name: string) => findAction(can, name)
  const auto = has('auto_merge')
  const isOn =
    !!item.merge?.auto || !!has('stop_auto_merge') || isQueued(answer)
  return {
    state: item.state.category,
    conflicts: item.merge?.state === 'conflict',
    checks: checks?.length
      ? CHECKS[summarizeChecks(checks, unread).tone]
      : unread.includes('checks')
        ? 'pending'
        : null,
    autoMerge: isOn ? true : auto ? false : undefined,
    misses: item.merge?.state === 'blocked' || item.merge?.state === 'waiting',
    methods: methodsOf(has('merge') ?? auto),
    canMerge: !!has('merge'),
    canMarkReady: !!has('ready'),
    // An optional check can be red on one that is ready: nothing to wait for.
    canTurnOnAutoMerge:
      !!auto && !auto.blocked && item.merge?.state !== 'ready',
  }
}

/** What is said while it goes in by itself; `null` when it doesn't. */
export function waitLabel(answer: ItemAnswer): string | null {
  const { queue, auto } = answer.item.merge ?? {}
  if (isQueued(answer)) return queueLabel(queue?.position, queue?.state)
  return mergeFacts(answer).autoMerge
    ? `${autoMergeLabel(auto?.method)} is on`
    : null
}

/** The one button that counts, in T3's order (`lib/merge-button.ts`). */
export function primaryOf(answer: ItemAnswer): Primary | null {
  const { item, can } = answer
  const { category } = item.state
  if (category === 'merged' || category === 'closed') return { kind: 'state' }
  if (item.kind === 'issue') return null
  const does = mainButton(mergeFacts(answer))
  switch (does) {
    case 'resolve':
      return { kind: 'conflicts' }
    case 'auto-merge-is-on':
      return { kind: 'waits' }
    case 'ready': {
      const action = findAction(can, 'ready')
      return action ? { kind: 'action', action } : null
    }
    case 'merge':
    case 'turn-on-auto-merge': {
      const action = findAction(can, does === 'merge' ? does : 'auto_merge')
      return action ? { kind: 'merge', does, action } : null
    }
    default:
      return null
  }
}
