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

/** What failed among a batch's entries inside a call that succeeded. */
export function failedEntries(results) {
  const entries = Array.isArray(results) ? results.map(record) : []
  const failed = entries.filter((entry) => entry?.success === false)
  if (failed.length === 0) return undefined
  if (entries.length > 1) {
    return { all: failed.length === entries.length, line: `${failed.length} of ${entries.length} failed` }
  }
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

/** A row is on screen without anyone opening it: the usual ways to hand a
    command a credential are covered. The opened card shows the command. */
export function withoutSecrets(command) {
  return (
    command
      .slice(0, 1000)
      // A header in quotes, then one without.
      .replace(
        /((["'])[\w-]*(?:authorization|cookie|token|api-key|secret)\s*:\s*)(?:(?!\2).)+/gi,
        '$1•••',
      )
      .replace(
        /((?:^|\s)[\w-]*(?:authorization|cookie|token|api-key|secret):)[^\s'"]+/gi,
        '$1•••',
      )
      // The sign-in of an address, and curl's.
      .replace(/(:\/\/)[^\s/@'"]+@/g, '$1•••@')
      .replace(
        /(\bcurl\b.*?\s(?:-u|--user)[ =]?(["'])[^:'"]+:)(?:(?!\2).)+/g,
        '$1•••',
      )
      .replace(
        /(\bcurl\b.*?\s(?:-u|--user)[ =]?[^\s:'"]+:)[^\s'"]+/g,
        '$1•••',
      )
      // --token x, API_KEY=x, AWS_SECRET_ACCESS_KEY=x
      .replace(
        /((?:(?<![\w-])--?(?!-|no-)[\w-]*(?:token|secret|password|passwd|api-?key)(?:=|\s+(?!-))|\b\w*(?:token|secret|password|passwd|api_?key|secret_\w*key|private_key)=))("[^"]*"|'[^']*'|[^\s'"]+)/gi,
        '$1•••',
      )
  )
}

/** `TypeError: x`, `json.decoder.JSONDecodeError: x`, `Error [CODE]: x` */
const NAMES_THE_ERROR = /^[\w.]*(?:Error|Exception|Interrupt)\b/

/** Why a command or a script that ended did not succeed; undefined when it did. */
export function commandFailure(output) {
  const { exit_code: exit, timed_out: timedOut, stderr, stdout } = record(output) ?? {}
  if (timedOut === true) return 'timed out'
  // Null is one a signal ended; a code runner writes that as -1.
  if (exit === null || exit === -1) return 'killed'
  if (typeof exit !== 'number' || exit === 0) return undefined
  const linesOf = (stream) =>
    (typeof stream === 'string' ? stream.split('\n') : []).map((line) => line.trim()).filter(Boolean)
  // What it printed is no reason as long as it named one.
  const complaint = linesOf(stderr)
  const lines = complaint.length > 0 ? complaint : linesOf(stdout)
  // Past a traceback's header or the place in the file, if a line says more.
  const said = lines.find((line) => NAMES_THE_ERROR.test(line)) ?? lines[0]
  return said ? `exit ${exit} · ${withoutSecrets(said)}` : `exit ${exit}`
}
