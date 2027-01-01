/**
 * What one call did, in the words of its row: a glyph, a verb ("Read",
 * "Edited", "Ran"), its object in mono and how it came out ("+6 −3",
 * "14 passed"). Read from the arguments and the result alone, for the
 * functions the console knows; any other function keeps its id as its name.
 * Total on purpose: a shape it cannot read only leaves a part out.
 */

import { unwrapEnvelope } from '@/components/chat/sandbox/parsers'

export type CallGlyphName =
  | 'read'
  | 'search'
  | 'edit'
  | 'create'
  | 'delete'
  | 'move'
  | 'folder'
  | 'command'
  | 'web'
  | 'web-search'
  | 'function'
  | 'models'
  | 'data'
  | 'sandbox'
  | 'memory'
  | 'agent'
  | 'plan'
  | 'other'

export type CallOutcomeTone = 'ok' | 'alert'

export interface CallOutcome {
  text: string
  tone?: CallOutcomeTone
}

export interface CallWords {
  glyph: CallGlyphName
  /** What it did; absent, the function id names the call better. */
  title?: string
  /** What it did it to, in mono. */
  object?: string
  /** The object uncut, for a pointer that rests on it. */
  objectTitle?: string
  /** How it came out. Empty while it runs, or when there is nothing to say. */
  outcome: readonly CallOutcome[]
  /** It settled, and its own result says it did not work (an exit code). */
  failed: boolean
  /** Why, when the result says it in words. */
  reason?: string
  /** A command that worked: the row draws a check, not the glyph. */
  passed: boolean
}

type Json = Record<string, unknown>

function record(value: unknown): Json | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Json)
    : null
}

function list(value: unknown): readonly unknown[] {
  return Array.isArray(value) ? value : []
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

function count(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString('en-US')} ${n === 1 ? one : many}`
}

/** The last part of a path, which is what tells two rows apart. */
export function baseName(path: string): string {
  return path.split('/').filter(Boolean).pop() ?? path
}

/** Lines in a text, as `wc` and the coder worker count them. */
function lineCount(content: unknown): number {
  if (typeof content !== 'string' || content.length === 0) return 0
  const lines = content.split('\n')
  return lines[lines.length - 1] === '' ? lines.length - 1 : lines.length
}

/* ── verbs ───────────────────────────────────────────────────────────── */

/** While it runs, and once it is over. */
type Verb = readonly [running: string, done: string, asked: string]

const READ: Verb = ['Reading', 'Read', 'Read']
const SEARCH: Verb = ['Searching', 'Searched', 'Search']
const EDIT: Verb = ['Editing', 'Edited', 'Edit']
const CREATE: Verb = ['Creating', 'Created', 'Create']
const DELETE: Verb = ['Deleting', 'Deleted', 'Delete']
const MOVE: Verb = ['Moving', 'Moved', 'Move']
const LIST: Verb = ['Listing', 'Listed', 'List']
const RUN: Verb = ['Running', 'Ran', 'Run']
const SEND: Verb = ['Sending', 'Sent', 'Send']
const FETCH: Verb = ['Fetching', 'Fetched', 'Fetch']

/** One file is its own name; several are a count, and the first names. */
function files(
  verb: string,
  paths: readonly string[],
): Pick<CallWords, 'title' | 'object' | 'objectTitle'> {
  if (paths.length === 0) return { title: verb }
  const names = [...new Set(paths.map(baseName))]
  return {
    title: paths.length === 1 ? verb : `${verb} ${paths.length} files`,
    object: names.slice(0, 3).join(' · '),
    objectTitle: paths.join('\n'),
  }
}

/* ── commands ────────────────────────────────────────────────────────── */

/** What a shell would show: a string as it is, an argv joined. */
function commandOf(input: Json): string | undefined {
  const head = input.command ?? input.cmd
  if (Array.isArray(head)) return text(head.join(' '))
  const command = text(head)
  if (!command) return undefined
  const args = list(input.args).filter(
    (arg): arg is string => typeof arg === 'string',
  )
  return [command, ...args].join(' ')
}

/** The first line of a program that says something. */
function firstLine(code: unknown): string | undefined {
  return typeof code === 'string'
    ? code
        .split('\n')
        .map((line) => line.trim())
        .find(Boolean)
    : undefined
}

// biome-ignore lint/suspicious/noControlCharactersInRegex: an escape sequence starts with one
const ANSI = /\u001b\[[0-9;?]*[A-Za-z]/g

interface Totals {
  passed: number
  failed: number
}

/**
 * The totals a test runner prints last: vitest, jest, pytest, mocha, node
 * and cargo. Only a line that is clearly one of them counts, so a program
 * that happens to print "3 passed" in a sentence is not read as a test run.
 */
export function testTotals(stdout: unknown): Totals | null {
  if (typeof stdout !== 'string' || !stdout) return null
  const lines = stdout.slice(-16_384).replace(ANSI, '').split('\n')
  let cargo = null as Totals | null
  let node = null as Partial<Totals> | null
  const number = (line: string, word: string): number =>
    Number(new RegExp(`(\\d+) ${word}`).exec(line)?.[1] ?? 0)
  let found = null as Totals | null
  for (const line of lines) {
    const suite = /^test result: \w+\. (\d+) passed; (\d+) failed/.exec(line)
    if (suite) {
      cargo = {
        passed: (cargo?.passed ?? 0) + Number(suite[1]),
        failed: (cargo?.failed ?? 0) + Number(suite[2]),
      }
      continue
    }
    const tap = /^(?:# |ℹ )(pass|fail) (\d+)\s*$/.exec(line)
    if (tap) {
      node = { ...node, [tap[1] === 'pass' ? 'passed' : 'failed']: +tap[2] }
      continue
    }
    if (
      // vitest `Tests  1 failed | 13 passed (14)`, jest `Tests: 2 failed, 14 total`
      /^\s*Tests:?\s+\d+ (?:failed|passed|skipped|todo)/.test(line) ||
      // pytest `==== 1 failed, 13 passed in 0.12s ====`
      /^=+ .*\d+ (?:passed|failed).* in [\d.:]+/.test(line)
    ) {
      found = { passed: number(line, 'passed'), failed: number(line, 'failed') }
      continue
    }
    const mocha = /^\s+(\d+) (passing|failing)\b/.exec(line)
    if (mocha) {
      found = {
        passed:
          mocha[2] === 'passing' ? Number(mocha[1]) : (found?.passed ?? 0),
        failed:
          mocha[2] === 'failing' ? Number(mocha[1]) : (found?.failed ?? 0),
      }
    }
  }
  const totals =
    found ??
    cargo ??
    (node ? { passed: node.passed ?? 0, failed: node.failed ?? 0 } : null)
  return totals && totals.passed + totals.failed > 0 ? totals : null
}

/** How a process ended, from the fields every runner of the engine returns. */
function commandOutcome(
  output: Json | null,
): Pick<CallWords, 'outcome' | 'failed' | 'passed'> {
  const none = { outcome: [], failed: false, passed: false }
  if (!output) return none
  if (output.timed_out === true)
    return {
      outcome: [{ text: 'Timed out', tone: 'alert' }],
      failed: true,
      passed: false,
    }
  const exit = output.exit_code ?? output.exitCode
  const totals = testTotals(output.stdout)
  if (typeof exit !== 'number') return none
  if (exit !== 0)
    return {
      outcome: [
        {
          text: totals?.failed ? `${totals.failed} failed` : `Exited ${exit}`,
          tone: 'alert',
        },
      ],
      failed: true,
      passed: false,
    }
  return {
    outcome: totals?.passed
      ? [{ text: `${totals.passed} passed`, tone: 'ok' }]
      : // The row's check already says it.
        [],
    failed: false,
    passed: true,
  }
}

/* ── files ───────────────────────────────────────────────────────────── */

/** What the first file that did not work says about it. */
function entryError(refused: readonly unknown[]): { reason?: string } {
  const reason = text(record(record(refused[0])?.error)?.message)
  return reason ? { reason } : {}
}

/** `+6`, `−3`: what the arguments add and take away. Null with a pattern
 *  replacement, whose size only the worker knew. */
function changeCounts(
  specs: readonly unknown[],
): { additions: number; deletions: number } | null {
  let additions = 0
  let deletions = 0
  for (const spec of specs) {
    const file = record(spec)
    if (!file) return null
    if (typeof file.content === 'string') {
      additions += lineCount(file.content)
      continue
    }
    for (const raw of list(file.ops)) {
      const op = record(raw)
      if (!op || op.op === 'replace') return null
      const from = op.from_line
      const to = op.to_line
      additions += lineCount(op.content)
      if (typeof from === 'number' && typeof to === 'number')
        deletions += Math.max(0, to - from + 1)
    }
  }
  return { additions, deletions }
}

function changeOutcome(
  specs: readonly unknown[],
  results: readonly unknown[],
): Pick<CallWords, 'outcome' | 'failed' | 'reason'> {
  const refused = results.filter((result) => record(result)?.success === false)
  const failures = refused.length
  // A file that was not written added nothing, whatever the request says.
  const written =
    failures > 0
      ? specs.filter((_, index) => record(results[index])?.success !== false)
      : specs
  const counts = written.length > 0 ? changeCounts(written) : null
  const outcome: CallOutcome[] = []
  if (counts?.additions)
    outcome.push({ text: `+${counts.additions}`, tone: 'ok' })
  if (counts?.deletions)
    outcome.push({ text: `−${counts.deletions}`, tone: 'alert' })
  if (failures > 0) outcome.push({ text: `${failures} failed`, tone: 'alert' })
  return {
    outcome,
    failed: failures > 0 && failures === results.length,
    ...entryError(refused),
  }
}

/** The paths a `files` / `paths` / `path` request names. */
function pathsOf(input: Json): string[] {
  const many = [...list(input.files), ...list(input.paths)]
    .map((entry) => text(entry) ?? text(record(entry)?.path))
    .filter((path): path is string => path !== undefined)
  if (many.length > 0) return many
  const one = text(input.path)
  return one ? [one] : []
}

/* ── the table ───────────────────────────────────────────────────────── */

/** `asked` is a call that has not happened: it waits for a person, was
 *  refused, or failed. */
type Tense = 'running' | 'done' | 'asked'

interface Context {
  input: Json
  output: Json | null
  /** Nothing came out yet. */
  running: boolean
  tense: Tense
}

type Words = Partial<CallWords> & Pick<CallWords, 'glyph'>

const word = (verb: Verb, tense: Tense) =>
  verb[tense === 'running' ? 0 : tense === 'done' ? 1 : 2]

/** `rfc-editor.org/rfc/rfc9110`: an address without what every one has. */
function shortUrl(url: string): string {
  return url.replace(/^https?:\/\/(?:www\.)?/, '').replace(/\/$/, '')
}

function readFiles({ input, tense }: Context): Words {
  return { glyph: 'read', ...files(word(READ, tense), pathsOf(input)) }
}

function search({ input, output, tense }: Context): Words {
  const query = text(input.query) ?? text(input.pattern) ?? text(input.regex)
  const lines = output?.content_matches ?? output?.matches
  const paths = list(output?.path_matches).length
  const found = Array.isArray(lines)
    ? [
        lines.length > 0 ? count(lines.length, 'line') : null,
        paths > 0 ? count(paths, 'path') : null,
      ].filter((part): part is string => part !== null)
    : null
  return {
    glyph: 'search',
    title: word(SEARCH, tense),
    object: query,
    outcome: found
      ? [{ text: found.length > 0 ? found.join(' · ') : 'no matches' }]
      : [],
  }
}

function folder({ input, output, tense }: Context): Words {
  const path = text(input.path)
  const entries = output?.entries ?? output?.children
  return {
    glyph: 'folder',
    title: word(LIST, tense),
    object: path ? baseName(path) : undefined,
    objectTitle: path,
    outcome: Array.isArray(entries)
      ? [{ text: count(entries.length, 'entry', 'entries') }]
      : [],
  }
}

function change(
  glyph: CallGlyphName,
  verb: Verb,
  { input, output, running, tense }: Context,
): Words {
  const specs = list(input.files)
  return {
    glyph,
    ...files(word(verb, tense), pathsOf(input)),
    ...(running
      ? {}
      : changeOutcome(
          specs.length > 0 ? specs : [input],
          list(output?.results),
        )),
  }
}

function createFiles(context: Context): Words {
  // Writing over a file that was there is a change to it.
  const specs = list(context.input.files)
  const over =
    specs.length > 0 && specs.every((spec) => record(spec)?.overwrite === true)
  return over
    ? change('edit', EDIT, context)
    : change('create', CREATE, context)
}

function deleteFiles({ input, output, tense }: Context): Words {
  const results = list(output?.results)
  const refused = results.filter((result) => record(result)?.success === false)
  const failures = refused.length
  return {
    glyph: 'delete',
    ...files(word(DELETE, tense), pathsOf(input)),
    outcome:
      failures > 0 ? [{ text: `${failures} failed`, tone: 'alert' }] : [],
    failed: failures > 0 && failures === results.length,
    ...entryError(refused),
  }
}

function moveFiles({ input, tense }: Context): Words {
  const specs = list(input.files)
  const moves = (specs.length > 0 ? specs : [input])
    .map((spec) => {
      const move = record(spec)
      const from = text(move?.from) ?? text(move?.src)
      const to = text(move?.to) ?? text(move?.dst)
      return from && to ? { from, to } : null
    })
    .filter((move): move is { from: string; to: string } => move !== null)
  const verb = word(MOVE, tense)
  if (moves.length === 0) return { glyph: 'move', title: verb }
  return {
    glyph: 'move',
    title: moves.length === 1 ? verb : `${verb} ${moves.length} files`,
    object: moves
      .slice(0, 2)
      .map((move) => `${baseName(move.from)} → ${baseName(move.to)}`)
      .join(' · '),
    objectTitle: moves.map((move) => `${move.from} → ${move.to}`).join('\n'),
  }
}

function command({ input, output, running, tense }: Context): Words {
  return {
    glyph: 'command',
    title: word(RUN, tense),
    object: commandOf(input),
    ...(running ? {} : commandOutcome(output)),
  }
}

function sandboxRun(context: Context): Words {
  const { input, output, running, tense } = context
  return {
    glyph: 'sandbox',
    title: `${word(RUN, tense)} in a sandbox`,
    object: commandOf(input) ?? firstLine(input.code),
    ...(running ? {} : { ...commandOutcome(output), passed: false }),
  }
}

function fetched({ input, output, running, tense }: Context): Words {
  const url = text(input.url)
  const status = output?.status
  return {
    glyph: 'web',
    title: word(FETCH, tense),
    object: url ? shortUrl(url) : undefined,
    objectTitle: url,
    outcome:
      typeof status === 'number'
        ? [
            {
              text: String(status),
              ...(status >= 400 ? { tone: 'alert' as const } : {}),
            },
          ]
        : [],
    failed: !running && output?.ok === false,
    ...(output?.ok === false && text(output.message)
      ? { reason: text(output.message) }
      : {}),
  }
}

/** A file an agent of another harness read (`{ title, input, locations }`). */
function agentRead({ input, tense }: Context): Words {
  const own = record(input.input)
  const path =
    text(record(list(input.locations)[0])?.path) ??
    text(own?.file_path) ??
    text(own?.path) ??
    text(own?.filePath)
  return { glyph: 'read', ...files(word(READ, tense), path ? [path] : []) }
}

/** Who was sent. What the agent does now is under the row, on its own line. */
function spawned({ input, tense }: Context): Words {
  return {
    glyph: 'agent',
    title: `${word(SEND, tense)} a sub-agent`,
    object: text(record(input.subagent_display)?.name) ?? undefined,
  }
}

const KNOWN: Readonly<Record<string, (context: Context) => Words>> = {
  'agent::read': agentRead,
  'coder::read-file': readFiles,
  'shell::fs::read': readFiles,
  'sandbox::fs::read': readFiles,
  'coder::search': search,
  'shell::fs::grep': search,
  'sandbox::fs::grep': search,
  'coder::tree': folder,
  'coder::list-folder': folder,
  'shell::fs::ls': folder,
  'sandbox::fs::ls': folder,
  'coder::update-file': (context) => change('edit', EDIT, context),
  'coder::create-file': createFiles,
  'shell::fs::write': createFiles,
  'sandbox::fs::write': createFiles,
  'coder::delete-file': deleteFiles,
  'shell::fs::rm': deleteFiles,
  'sandbox::fs::rm': deleteFiles,
  'coder::move': moveFiles,
  'shell::fs::mv': moveFiles,
  'sandbox::fs::mv': moveFiles,
  'shell::exec': command,
  'shell::exec_bg': command,
  'sandbox::exec': sandboxRun,
  'sandbox::run': sandboxRun,
  'sandbox-code-runner::run': sandboxRun,
  'harness::spawn': spawned,
  'web::fetch': fetched,
  'web::search': (context) => ({
    ...search(context),
    glyph: 'web-search',
    title: `${word(SEARCH, context.tense)} the web`,
    outcome: Array.isArray(context.output?.results)
      ? [{ text: count(list(context.output?.results).length, 'result') }]
      : [],
  }),
}

/** The glyph of a call nobody wrote a sentence for, by who serves it. */
const FAMILY: Readonly<Record<string, CallGlyphName>> = {
  coder: 'read',
  shell: 'command',
  sandbox: 'sandbox',
  'sandbox-code-runner': 'sandbox',
  'code-runner': 'command',
  web: 'web',
  browser: 'web',
  state: 'data',
  database: 'data',
  storage: 'data',
  engine: 'function',
  directory: 'function',
  router: 'models',
  memory: 'memory',
  harness: 'agent',
}

/** The kinds an agent of another harness names its own calls by
 *  (`agent::<kind>`, written by acp-client). */
const AGENT_KIND: Readonly<Record<string, CallGlyphName>> = {
  read: 'read',
  edit: 'edit',
  delete: 'delete',
  move: 'move',
  search: 'search',
  execute: 'command',
  fetch: 'web',
  think: 'memory',
  plan: 'plan',
  subagent: 'agent',
}

export function callGlyph(functionId: string): CallGlyphName {
  const [family, kind = ''] = functionId.split('::')
  if (family === 'agent') return AGENT_KIND[kind] ?? 'other'
  return FAMILY[family] ?? 'other'
}

export function callWords(
  functionId: string,
  input: unknown,
  output: unknown,
  /** `asked`: it waits for a person, was refused, or failed. */
  running: boolean | 'asked' = false,
): CallWords {
  const unwrapped = record(unwrapEnvelope(output))
  const say = (tense: Tense) =>
    KNOWN[functionId]?.({
      input: record(unwrapEnvelope(input)) ?? {},
      output: unwrapped && 'error' in unwrapped ? null : unwrapped,
      running: running !== false,
      tense,
    })
  const settled = say(
    running === 'asked' ? 'asked' : running ? 'running' : 'done',
  )
  // No file was written: "Edited" would be false.
  const known =
    settled?.failed && isFileChange(functionId) ? say('asked') : settled
  return {
    outcome: [],
    failed: false,
    passed: false,
    ...(known ?? { glyph: callGlyph(functionId) }),
  }
}

/** How a worker's own line starts when it leads with how the call ended
 *  (`exit 1 · make`, `failed · /work/a.ts`): that part goes to the row's
 *  trailing edge, the rest stays beside the title. */
const LED_BY_OUTCOME = /^(?:exit (\d+)|(failed))(?: · ([\s\S]+))?$/

export function splitSummaryLine(line: string): {
  outcome: readonly CallOutcome[]
  passed: boolean
  rest?: string
} {
  const led = LED_BY_OUTCOME.exec(line)
  if (!led) return { outcome: [], passed: false, rest: line }
  const [, exit, , rest] = led
  const passed = exit === '0'
  return {
    outcome: passed
      ? []
      : [{ text: exit ? `Exited ${exit}` : 'Failed', tone: 'alert' }],
    passed,
    ...(rest ? { rest } : {}),
  }
}

/** Whether the function edits files: its row already says which and by how
 *  much, so the worker's card of the same facts waits until it is opened. */
const FILE_CHANGES: ReadonlySet<string> = new Set([
  'coder::create-file',
  'coder::update-file',
  'coder::delete-file',
])

export function isFileChange(functionId: string): boolean {
  return FILE_CHANGES.has(functionId)
}
