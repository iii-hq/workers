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
  // A person's answer on a card of the harness (call_card.rs).
  if (details?.error === 'denied_by_person') return 'declined'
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

/**
 * The title of a call that runs a command or code, or searches for something:
 * what the agent said it is for, else the plain sentence. A call that waits for
 * approval gets the plain sentence.
 */
export function intentTitle(message, forms, thing, state = callState(message)) {
  const said = typeof message.description === 'string' ? message.description.trim() : ''
  return state !== 'waiting' && said ? said : actionTitle(state, forms, thing)
}

/** What failed among a batch's entries inside a call that succeeded. */
export function failedEntries(results, { quote = true } = {}) {
  const entries = Array.isArray(results) ? results.map(record) : []
  const failed = entries.filter((entry) => entry?.success === false)
  if (failed.length === 0) return undefined
  if (entries.length > 1) {
    return { all: failed.length === entries.length, line: `${failed.length} of ${entries.length} failed` }
  }
  if (!quote) return { all: true, line: 'failed' }
  const { error } = failed[0]
  const line = typeof error === 'string' ? error : record(error)?.message
  return { all: true, ...(typeof line === 'string' && line.trim() ? { line } : {}) }
}

/** The files a sentence names: one with its link, several by their count. */
export function namedFiles(paths) {
  const named = paths.filter((path) => typeof path === 'string' && path.trim() !== '')
  if (named.length === 0) return undefined
  if (named.length > 1) return { thing: `${named.length} files` }
  const [file] = named
  const text = file.split(/[\\/]/).filter(Boolean).at(-1) ?? file
  return { thing: text, link: { text, to: { file } } }
}

/** Why a command or a script that ended did not succeed; undefined when it did. */
export function commandFailure(output) {
  const { exit_code: exit, timed_out: timedOut } = record(output) ?? {}
  if (timedOut === true) return 'timed out'
  // Null is one a signal ended; a code runner writes that as -1.
  if (exit === null || exit === -1) return 'killed'
  return typeof exit === 'number' && exit !== 0 ? `exit ${exit}` : undefined
}
