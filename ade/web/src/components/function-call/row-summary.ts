/**
 * The one-line facts a settled function-call row shows at its trailing edge, and the
 * one-line reason a failed row shows under its title. Both read the raw
 * output a card is allowed to display (post-`redactRaw`), so nothing here
 * can leak a value the card itself would mask.
 */

import { formatDuration } from '@iii-dev/console-ui/format'
import type { FunctionCallRowSummary } from '@/types/injectable-ui'
import { normalizeRowLink } from './row-link'

/**
 * `87ms`, `1.2s`, `2m 05s` — the console's shared duration scale, plus the
 * traces page's `μs` below a millisecond: a lot of what an agent dispatches
 * is engine-local and finishes in microseconds, where `0ms` reads like the
 * call never happened.
 */
export function formatRowDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '0μs'
  if (ms < 1) return `${Math.max(1, Math.round(ms * 1000))}μs`
  return formatDuration(ms)
}

function unwrapEnvelope(output: unknown): unknown {
  if (!output || typeof output !== 'object' || Array.isArray(output))
    return output
  const o = output as Record<string, unknown>
  if (Array.isArray(o.content) && 'details' in o) return o.details
  return output
}

/** Plurals the `s` rules get wrong, both ways (`children` is not `childrens`). */
const IRREGULAR: Record<string, string> = {
  child: 'children',
  person: 'people',
}
const IRREGULAR_SINGULAR = Object.fromEntries(
  Object.entries(IRREGULAR).map(([one, many]) => [many, one]),
)

/** `files` → `file`, `matches` → `match`, `entries` → `entry`. */
function singular(noun: string): string {
  if (noun in IRREGULAR_SINGULAR) return IRREGULAR_SINGULAR[noun]
  if (noun in IRREGULAR) return noun
  if (/ies$/.test(noun)) return noun.replace(/ies$/, 'y')
  if (/(ch|sh|ss|x)es$/.test(noun)) return noun.replace(/es$/, '')
  if (/ss$/.test(noun)) return noun
  return noun.replace(/s$/, '')
}

function plural(noun: string): string {
  if (noun in IRREGULAR) return IRREGULAR[noun]
  if (/[^aeiou]y$/.test(noun)) return noun.replace(/y$/, 'ies')
  if (/(ch|sh|ss|x)$/.test(noun)) return `${noun}es`
  return `${noun}s`
}

function pluralize(n: number, noun: string): string {
  return `${n.toLocaleString('en-US')} ${n === 1 ? noun : plural(noun)}`
}

/** Lists a status report carries beside its state, never its answer. */
const SIDE_LISTS = new Set(['children'])

/**
 * A short count the reader can scan without opening the row: `4 results`
 * for a list, `3 files` for a single array field, `exit 0` for a process.
 * Null when the output has no obvious countable shape — a wrong guess is
 * worse than no summary.
 */
export function resultSummary(output: unknown): string | null {
  const value = unwrapEnvelope(output)
  if (value === null || value === undefined) return null
  if (Array.isArray(value)) return pluralize(value.length, 'result')
  if (typeof value !== 'object') return null
  const record = value as Record<string, unknown>
  if ('error' in record) return null

  const exit = record.exit_code ?? record.exitCode
  if (typeof exit === 'number') return `exit ${exit}`

  const arrays = Object.entries(record).filter(([, v]) => Array.isArray(v))

  // A status report (`harness::status` and the like): its one list is a
  // side field (a child session's own `children`), not the answer, so
  // counting it misleads ("0 children" for a sub-agent that exists). The
  // state is what the row should say. A result that carries its own subject
  // list keeps the count: `harness::ask` returns `questions` with the status
  // it had when asked (`awaiting_answer`), which a later answer or dismissal
  // would contradict, while "2 questions" stays true.
  if (
    typeof record.status === 'string' &&
    arrays.every(([key]) => SIDE_LISTS.has(key))
  ) {
    const status = record.status.trim()
    return status && status.length <= 24 ? status.replace(/_/g, ' ') : null
  }

  if (arrays.length === 1) {
    const [key, list] = arrays[0] as [string, unknown[]]
    return pluralize(list.length, singular(key.replace(/_/g, ' ')))
  }

  for (const key of ['count', 'total', 'matches']) {
    const n = record[key]
    if (typeof n === 'number') return pluralize(n, 'result')
  }
  return null
}

const SUBTITLE_MAX = 160

/** One line of at most 160 characters, cut at its end. */
export function clip(text: string): string {
  const line = text.replace(/\s+/g, ' ').trim()
  return line.length > SUBTITLE_MAX
    ? `${line.slice(0, SUBTITLE_MAX - 1)}…`
    : line
}

type Fields = Record<string, unknown>

/** `details.error` of a call that was refused before it ran. */
const REFUSALS = new Map<unknown, string>([
  ['denied_by_person', 'Denied by user'],
  ['hook_denied', 'Denied by a hook'],
  ['policy_denied', 'Denied by policy'],
])

/**
 * Calls that run something or search for something: a closed row says how they
 * ended, the opened one has the error.
 */
const RUNS_OR_SEARCHES =
  /^(?:claude-code::(?:Bash|BashOutput|TaskOutput|Grep|Glob)|codex::shell|agent::(?:execute|search)|shell::(?:exec|exec_bg|status|fs::grep|fs::sed)|sandbox::(?:exec|run|fs::grep|fs::sed)|(?:sandbox-)?code-runner::run|coder::(?:search|update-file))$/

/** `exit 1` where the error begins with the code, as Claude Code's does, also
 *  in a code block. */
const exitOf = (said: unknown): string => {
  const code =
    typeof said === 'string' ? /^[\s`]*Exit code (\d+)\b/.exec(said)?.[1] : null
  return code ? `exit ${code}` : 'Failed'
}

/**
 * Why a call failed, from the `{ error }` envelope soft failures ride on. A
 * gate denial names who denied it; anything else surfaces the message, then
 * the kind, then the code. Null when the output carries no error.
 */
export function errorSubtitle(output: unknown, functionId = ''): string | null {
  if (!output || typeof output !== 'object' || Array.isArray(output))
    return null
  const error = (output as { error?: unknown }).error
  if (error === undefined) return null
  if (typeof error === 'string') {
    return RUNS_OR_SEARCHES.test(functionId)
      ? exitOf(error)
      : clip(error) || 'Failed'
  }
  if (!error || typeof error !== 'object') return 'Failed'
  const e = error as Record<string, unknown>
  const details = e.details
  if (
    details &&
    typeof details === 'object' &&
    !Array.isArray(details) &&
    (details as Record<string, unknown>).status === 'denied'
  ) {
    const by = (details as Record<string, unknown>).denied_by
    const reason = (details as Record<string, unknown>).reason
    const who = typeof by === 'string' && by ? ` by ${by}` : ''
    const why =
      typeof reason === 'string' && reason && !RUNS_OR_SEARCHES.test(functionId)
        ? ` · ${clip(reason)}`
        : ''
    return `Denied${who}${why}`
  }
  const refusal = REFUSALS.get((details as Fields | undefined)?.error)
  if (refusal) return refusal
  if (RUNS_OR_SEARCHES.test(functionId)) return exitOf(e.message)
  for (const key of ['message', 'kind', 'code']) {
    const v = e[key]
    if (typeof v === 'string' && v.trim()) return clip(v)
  }
  return 'Failed'
}

/**
 * The output of a settled call whose result was left out of the page, for a
 * renderer's `rowSummary`: over, failed or not, with no words. With no output
 * at all it would read as a call that still runs. An error says that it is
 * unread: it may as well be a denial or a stop.
 */
export function unreadOutput(failed: boolean | undefined): unknown {
  const content: unknown[] = []
  return failed
    ? {
        error: {
          kind: 'function_error',
          message: '',
          details: { unread: true },
          content,
        },
      }
    : { content, details: null }
}

/**
 * A renderer's `rowSummary` as the row may show it: a title that is text and
 * not blank, and a subtitle only when it is text and not blank, each made
 * one line and clipped, `failed` only when it is `true`, and a link only when
 * the title still holds its text. Null for anything else, so the host's row
 * stays.
 */
export function normalizeRowSummary(
  value: unknown,
): FunctionCallRowSummary | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const { title, subtitle, failed, link } = value as Record<string, unknown>
  if (typeof title !== 'string' || !title.trim()) return null
  const summary: FunctionCallRowSummary = { title: clip(title) }
  if (typeof subtitle === 'string' && subtitle.trim())
    summary.subtitle = clip(subtitle)
  if (failed === true) summary.failed = true
  const named = normalizeRowLink(link)
  if (named) {
    const text = clip(named.text)
    if (summary.title.includes(text)) summary.link = { text, to: named.to }
  }
  return summary
}
