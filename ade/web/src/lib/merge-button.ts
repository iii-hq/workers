// Adapted from T3 Code
// (apps/web/src/components/pullRequest/pullRequestDetail.logic.ts and
// PullRequestDetailPanel.tsx). Copyright (c) 2026 T3 Tools Inc. MIT License,
// see ade/NOTICE.

/**
 * Which one button a pull request has, how it is merged, and what is said when
 * the service refuses. It takes plain facts, so whoever read them can use it.
 */

export interface MergeFacts {
  state: 'open' | 'draft' | 'merged' | 'closed'
  conflicts: boolean
  /** `null` when there are none, or nobody could read them. */
  checks: 'passing' | 'pending' | 'failing' | null
  /** The service merges it by itself; `undefined` when it doesn't say. */
  autoMerge: boolean | undefined
  /** Something else it needs is missing, such as a review. */
  misses: boolean
  /** How this repository lets it in, by the service's names. */
  methods: readonly string[]
  /** What this account may do. Auto-merge only while there is something to
   * wait for: with nothing missing the service merges at once. */
  canMerge: boolean
  canMarkReady: boolean
  canTurnOnAutoMerge: boolean
}

export type MainButton =
  | 'merged'
  | 'closed'
  | 'resolve'
  | 'ready'
  | 'auto-merge-is-on'
  | 'turn-on-auto-merge'
  | 'merge'

export function mainButton(facts: MergeFacts): MainButton | null {
  const { state, checks, autoMerge } = facts
  if (state === 'merged' || state === 'closed') return state
  if (facts.conflicts) return 'resolve'
  if (state === 'draft') return facts.canMarkReady ? 'ready' : null
  if (autoMerge) return 'auto-merge-is-on'
  if (facts.methods.length === 0) return null
  const waits = (checks !== null && checks !== 'passing') || facts.misses
  if (autoMerge === false && waits && facts.canTurnOnAutoMerge)
    return 'turn-on-auto-merge'
  return facts.canMerge ? 'merge' : null
}

const METHODS: Record<string, string> = {
  merge: 'Merge',
  squash: 'Squash and merge',
  rebase: 'Rebase and merge',
  'fast-forward': 'Fast-forward merge',
}

export const methodLabel = (method: string) => METHODS[method] ?? 'Merge'

export const autoMergeLabel = (method?: string | null) =>
  method ? `Auto-merge (${methodLabel(method).toLowerCase()})` : 'Auto-merge'

export type MergeStep = 'merge' | 'turn-on-auto-merge'

/**
 * Before the second click. It names what goes in: a phone has no tooltip. On
 * GitHub auto-merge can't promise the commit. The branch comes last: a long
 * name is cut off on a phone, and nothing else.
 */
export function sureLabel(
  does: MergeStep,
  commit: string,
  base: string,
  provider: string,
  /** The branch has a merge queue: that is where it goes. */
  queues?: boolean,
): string {
  if (queues)
    return does === 'merge'
      ? `Add ${commit.slice(0, 7)} to the merge queue of ${base}?`
      : `When checks pass, add to the queue of ${base}?`
  if (does === 'turn-on-auto-merge' && provider !== 'gitlab')
    return `Auto-merge, later pushes too, into ${base}?`
  const verb = does === 'merge' ? 'Merge' : 'Auto-merge'
  return `${verb} ${commit.slice(0, 7)} into ${base}?`
}

/** The one chosen here, or the one auto-merge has, or the last one anywhere. */
export function chooseMethod(
  allowed: readonly string[],
  ...wanted: (string | null | undefined)[]
): string {
  return (
    wanted.find((method) => method && allowed.includes(method)) ??
    allowed[0] ??
    'merge'
  )
}

const LAST = 'iii::merge-method'

export function readLastMethod(): string | null {
  try {
    return localStorage.getItem(LAST)
  } catch {
    return null
  }
}

export function keepLastMethod(method: string): void {
  try {
    localStorage.setItem(LAST, method)
  } catch {
    // Then the next pull request starts with the repository's first one.
  }
}

/**
 * Said before it is turned on, and while it is: GitHub keeps it on after a
 * push, so commits nobody has looked at go in; GitLab turns it off.
 */
export const autoMergeWaits = (provider: string) =>
  `It is merged by itself once nothing is missing. ${
    provider === 'gitlab'
      ? 'A push turns that off again.'
      : 'What is pushed until then goes in too.'
  }`

export const QUEUE_WAITS =
  'It is merged when its turn comes. A push takes it out of the queue.'

const IN_QUEUE: Record<string, string> = {
  queued: 'waiting',
  mergeable: 'ready to merge',
  unmergeable: 'cannot merge',
  locked: 'locked',
}

/** Its place in a merge queue, 1 is next, and how it stands there. */
export const queueLabel = (position?: number | null, state?: string | null) =>
  position
    ? `Queued (#${position}, ${IN_QUEUE[state ?? ''] ?? 'awaiting checks'})`
    : 'In the merge queue'

const HINTS = {
  merge:
    'Check that you have write access, that the checks it requires have passed, and that the branch has no conflicts.',
  'turn-on-auto-merge':
    'Check that this repository allows auto-merge, that you have write access, and that there is something left for it to wait on.',
  'turn-off-auto-merge':
    'Check that you have write access, and that it isn’t merged already.',
}

/** The function and the tool that were called: nothing for a person. */
const CALLED = /^[\w-]+(::[\w-]+)+: ((gh|glab) exited \d+:?\s*)?/

/** Says that it failed, and not why. */
const SAYS_NOTHING = [
  /^(github|gitlab)?\s*(cli|api|gh|glab)?\s*(command\s*)?failed\.?$/i,
  /^(gh |glab )?exited?( with)?( code| status)? \d+\.?$/i,
  /^unknown error\.?$/i,
]

const LONGEST = 320

/** The service's own reason, or what to look at when it gives none. */
export function refusal(what: keyof typeof HINTS, message: string): string {
  const reason = message.trim().replace(CALLED, '').trim()
  if (!reason || SAYS_NOTHING.some((pattern) => pattern.test(reason)))
    return `The service refused it. ${HINTS[what]}`
  const letters = [...reason]
  return letters.length > LONGEST
    ? `${letters
        .slice(0, LONGEST - 1)
        .join('')
        .trimEnd()}…`
    : reason
}
