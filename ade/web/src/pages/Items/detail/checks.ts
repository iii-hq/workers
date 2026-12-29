// From T3 Code (MIT), see ade/NOTICE.
import type { Check, CheckState } from '../types'

const STATES: Record<CheckState, string> = {
  passed: 'Passed',
  failed: 'Failed',
  running: 'Running',
  waiting: 'Waits for a person',
  skipped: 'Skipped',
}

/** One that isn't known here waits for somebody to look at it. */
export const stateOf = ({ state }: Check): CheckState =>
  Object.hasOwn(STATES, state) ? state : 'waiting'

/** The service's own word, and that nothing depends on it. */
export function checkWords(check: Check): string {
  const word = (
    check.name_of_state ||
    STATES[check.state] ||
    check.state
  ).replaceAll('_', ' ')
  const name = word.charAt(0).toUpperCase() + word.slice(1)
  return check.optional ? `${name}, may fail` : name
}

/** A failed job that is allowed to fail needs nobody. */
const needsSomebody = (check: Check) =>
  stateOf(check) === 'waiting' || (check.state === 'failed' && !check.optional)

/** Two workflows can have a check of the same name. */
export const nameOf = ({ group, name }: Check) =>
  group ? `${group} / ${name}` : name

const namesake = (checks: readonly Check[], check: Check) => {
  const all = checks.filter((one) => nameOf(one) === nameOf(check))
  return all.length === 1 ? all[0] : undefined
}

/**
 * The same check in a newer reading. After another run it has a new id; then
 * it goes by its name, but only where no other has or had the same one: what
 * is done from here has to be about the check somebody looks at.
 */
export const findCheck = (
  checks: readonly Check[],
  check: Check,
  before: readonly Check[],
): Check | undefined =>
  checks.find(({ id }) => id === check.id) ??
  (namesake(before, check) && namesake(checks, check))

export function groupChecks(checks: readonly Check[]) {
  return {
    attention: checks.filter(needsSomebody),
    running: checks.filter(({ state }) => state === 'running'),
    done: checks.filter(
      (check) => check.state !== 'running' && !needsSomebody(check),
    ),
  }
}

export type ChecksTone = 'failed' | 'waiting' | 'running' | 'passed'

/** All of them in a few words, and how they stand. `unread`: there are more. */
export function summarizeChecks(
  checks: readonly Check[],
  unread: readonly string[],
): {
  tone: ChecksTone
  text: string
} {
  const { attention, running, done } = groupChecks(checks)
  const mayFail = done.filter(({ state }) => state === 'failed').length
  const isPart = unread.includes('checks')
  const failed = attention.filter(({ state }) => state === 'failed').length
  const waiting = attention.length - failed
  const parts = [
    failed && `${failed} failed`,
    waiting && `${waiting} waiting`,
    running.length && `${running.length} running`,
  ].filter(Boolean)
  return {
    tone: failed
      ? 'failed'
      : waiting
        ? 'waiting'
        : running.length
          ? 'running'
          : isPart
            ? 'waiting'
            : 'passed',
    text: parts.length
      ? `${parts.join(' · ')} of ${checks.length}${isPart ? ' read' : ''}`
      : isPart
        ? 'Not all checks could be read'
        : mayFail
          ? `Passed, ${mayFail} failed that may`
          : 'All checks passed',
  }
}
