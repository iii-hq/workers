/**
 * Pure helpers for the words on a function call's row, for `rowSummary`.
 * Bundleable: import from `@iii-dev/console-ui/row-words`. The state is read
 * from the call itself, so a page that uses them words its rows on an older
 * console too.
 */

const record = (value) =>
  value !== null && typeof value === 'object' && !Array.isArray(value) ? value : undefined

/** The state of a call as a `FunctionCallRenderer` receives it. */
export function callState(message) {
  if (message.pendingApproval) return 'waiting'
  if (message.running) return 'running'
  if (message.output === undefined) return 'unanswered'
  const output = record(message.output)
  if (!output || !('error' in output)) return 'done'
  const details = record(record(output.error)?.details)
  // A person's answer at the approval gate (approval-gate `denial.rs`), a rule
  // of the gate or another hook, and the chat's own policy.
  if (details?.status === 'denied' && 'denied_by' in details) return 'declined'
  if (details?.error === 'hook_denied' || details?.error === 'policy_denied') return 'declined'
  // The harness's `stopped_result` and `interrupted_result`.
  if (details?.error === 'interrupted') return 'stopped'
  if (details?.error === 'cancelled' && 'cancelled_by' in details) return 'stopped'
  if (details?.unread === true) return 'unread'
  return 'failed'
}

/** One plain sentence for the row, in the tense of its state. */
export function actionTitle(state, [base, running, done], thing) {
  const words = {
    waiting: base,
    unread: base,
    unanswered: base,
    running,
    done,
    failed: `failed to ${base}`,
    declined: `declined to ${base}`,
    stopped: `stopped ${running}`,
  }[state]
  const sentence = thing ? `${words} ${thing}` : words
  return sentence.charAt(0).toUpperCase() + sentence.slice(1)
}
