/**
 * Pure readers for the `agent::<kind>` calls the acp-client worker writes to
 * the transcript. Arguments are `{ title, kind, locations?, input? }` with
 * `input` the agent's raw tool input; a result is the agent's text. Every
 * reader takes `unknown`, checks before it reads, and never throws: a shape
 * it does not know gives `null` or `undefined`, and the console keeps its
 * generic card.
 */

/** ACP's tool kinds, plus the worker's own `plan` and `subagent`. */
export const KINDS = [
  'read',
  'edit',
  'delete',
  'move',
  'search',
  'execute',
  'think',
  'fetch',
  'switch_mode',
  'other',
  'plan',
  'subagent',
] as const

/** Output or result text rendered: head and tail kept past this. */
export const MAX_OUTPUT_CHARS = 65536
const MAX_PLAN_ENTRIES = 50
export const MAX_FIELDS = 12
/** A command, one input field, or one diff side. */
export const MAX_FIELD_CHARS = 16384
export const MAX_LOCATIONS = 5
const MAX_DESCRIPTION_CHARS = 300
/** A command longer than this is shown whole in the body too. */
export const LONG_COMMAND_CHARS = 160
/** A string field up to this long, on one line, is a MetaRow item. */
export const SHORT_FIELD_CHARS = 120

const KIND_SET: ReadonlySet<string> = new Set(KINDS)

export function isAgentToolCall(functionId: string): boolean {
  return functionId.startsWith('agent::') && KIND_SET.has(functionId.slice('agent::'.length))
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function nonBlank(value: unknown): value is string {
  return typeof value === 'string' && value.trim() !== ''
}

/** The first value that is a non-blank string. */
export function firstText(...values: unknown[]): string | undefined {
  return values.find(nonBlank) as string | undefined
}

export interface CallArgs {
  title: string
  kind: string
  locations: { path: string; line?: number }[]
  input: Record<string, unknown>
  /** What the call has shown so far while it runs. */
  progress?: string
}

export function argsOf(input: unknown): CallArgs | null {
  if (!isPlainObject(input)) return null
  const locations: CallArgs['locations'] = []
  if (Array.isArray(input.locations)) {
    for (const item of input.locations) {
      if (!isPlainObject(item) || typeof item.path !== 'string') continue
      locations.push(typeof item.line === 'number' ? { path: item.path, line: item.line } : { path: item.path })
    }
  }
  const args: CallArgs = {
    title: typeof input.title === 'string' ? input.title : '',
    kind: typeof input.kind === 'string' ? input.kind : '',
    locations,
    input: isPlainObject(input.input) ? input.input : {},
  }
  if (nonBlank(input.progress)) args.progress = input.progress
  return args
}

/** An `agent::subagent` card: the agent's own sub-agent, and its iii session. */
export interface Subagent {
  title: string
  description?: string
  sessionId?: string
}

export function subagentOf(input: unknown): Subagent | null {
  if (!isPlainObject(input)) return null
  const title = firstText(input.title) ?? 'Sub-agent'
  const description = firstText(input.description)
  const sessionId = firstText(input.session_id)
  return {
    title,
    ...(description !== undefined && description.trim() !== title.trim() ? { description } : {}),
    ...(sessionId !== undefined ? { sessionId } : {}),
  }
}

/** Copied from ide's `quoteShellArg`: bare when safe, else single-quoted. */
function quoteShellArg(arg: string): string {
  if (arg === '') return "''"
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(arg)) return arg
  return `'${arg.replace(/'/g, `'\\''`)}'`
}

/** Claude's title while a Bash input still streams. */
const STREAMING_TITLE = 'Terminal'

/** A system shell that is handed one script: `/bin/zsh -lc `. */
const SHELL_RUN = /^(?:(?:\/usr(?:\/local)?|\/opt\/homebrew)?\/bin\/)?(?:ba|z)?sh -l?c +/

/** One shell word: quoted parts and plain characters, with nothing between, and
    after it only what the shell takes for the end of a word. */
const SHELL_WORD = /^((?:'[^']*'|"(?:[^"\\$`]|\\[\s\S])*"|\\[^\n]|[A-Za-z0-9_@%+=:,./-])+)[ \t\n]*$/
const WORD_PART = /'([^']*)'|"((?:[^"\\]|\\[\s\S])*)"|\\([\s\S])/g

/**
 * The script of a command that only starts a shell to run it, as Codex reports
 * a line that does several things: `/bin/zsh -lc 'cat a && rg b'`. Anything
 * else about the command, such as an argument after the script, keeps it whole.
 */
function withoutShell(command: string): string {
  const shell = SHELL_RUN.exec(command)
  const word = shell && SHELL_WORD.exec(command.slice(shell[0].length))?.[1]
  if (!word) return command
  const script = word.replace(
    WORD_PART,
    (_, single?: string, double?: string, escaped?: string) =>
      single ?? escaped ?? double?.replace(/\\([$`"\\\n])/g, (_all, char: string) => (char === '\n' ? '' : char)) ?? '',
  )
  return script.trim() ? script : command
}

/** The command, under whichever key the agent used. */
export function commandOf(args: CallArgs): string | undefined {
  const { input } = args
  const named = firstText(input.command, input.CommandLine, input.cmd)
  if (named !== undefined) return withoutShell(named)
  if (input.language === 'shell' && nonBlank(input.code)) return input.code
  const argv = input.command
  if (Array.isArray(argv) && argv.length > 0 && argv.every((part) => typeof part === 'string')) {
    return withoutShell(argv.map(quoteShellArg).join(' '))
  }
  if (nonBlank(args.title) && args.kind === 'execute' && args.title !== STREAMING_TITLE) return args.title
  return undefined
}

export function descriptionOf(args: CallArgs): string | undefined {
  const { input } = args
  const text = firstText(input.description, input.command_description, input.toolSummary)
  return text === undefined ? undefined : oneLine(text, MAX_DESCRIPTION_CHARS)
}

export function isExecuteCall(functionId: string, args: CallArgs): boolean {
  return commandOf(args) !== undefined && (functionId === 'agent::execute' || args.input.language === 'shell')
}

function textOf(blocks: unknown[]): string {
  let text = ''
  for (const block of blocks) {
    if (isPlainObject(block) && block.type === 'text' && typeof block.text === 'string') text += block.text
  }
  return text
}

/** A settled call's result text, whether the call failed, and how many
    pictures (`image` blocks) its result holds: the console draws those. */
export interface CallResult {
  text: string
  failed: boolean
  pictures: number
}

function picturesOf(content: unknown[]): number {
  return content.filter((block) => isPlainObject(block) && block.type === 'image').length
}

/** The result, from either output shape. */
export function resultOf(output: unknown): CallResult | null {
  if (!isPlainObject(output)) return null
  if (Array.isArray(output.content)) {
    return { text: textOf(output.content), failed: false, pictures: picturesOf(output.content) }
  }
  const error = output.error
  if (isPlainObject(error) && Array.isArray(error.content)) {
    return { text: textOf(error.content), failed: true, pictures: picturesOf(error.content) }
  }
  return null
}

function isHigh(code: number): boolean {
  return code >= 0xd800 && code <= 0xdbff
}

function isLow(code: number): boolean {
  return code >= 0xdc00 && code <= 0xdfff
}

/** The first `max` units, one fewer when the last would be half an emoji. */
function head(text: string, max: number): string {
  const end = max > 0 && isHigh(text.charCodeAt(max - 1)) ? max - 1 : max
  return text.slice(0, end)
}

/** Whitespace runs to one space, trimmed, at most `max` long with `…`. */
export function oneLine(text: string, max: number): string {
  const flat = text.replace(/\s+/g, ' ').trim()
  if (flat.length <= max) return flat
  return `${head(flat, max - 1)}…`
}

export function cutText(text: string, max: number): { text: string; cut: boolean } {
  if (text.length <= max) return { text, cut: false }
  return { text: head(text, max), cut: true }
}

/** The writer's marker on a result it capped. */
const CAP_MARKER = '\n… [truncated]'

/** Line endings, the cap marker, a JSON-quoted string, a code fence, the bound. */
export function cleanText(input: string): { text: string; truncated: boolean } {
  let text = input.replace(/\r\n?/g, '\n')
  let truncated = false
  if (text.endsWith(CAP_MARKER)) {
    text = text.slice(0, -CAP_MARKER.length)
    truncated = true
  }
  const trimmed = text.trim()
  if (trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(trimmed)
      if (typeof parsed === 'string') text = parsed
    } catch {
      // Not one JSON string: keep the text as written.
    }
  }
  const open = /^(`{3,})[\w-]*\n/.exec(text)
  if (open) {
    text = text.slice(open[0].length).replace(new RegExp(`(?:^|\\n)${open[1]}[ \\t]*\\n?$`), '')
  }
  if (text.length > MAX_OUTPUT_CHARS) {
    const half = MAX_OUTPUT_CHARS / 2
    const first = head(text, half)
    let tailStart = text.length - half
    if (isLow(text.charCodeAt(tailStart))) tailStart += 1
    text = `${first}\n… ${tailStart - first.length} characters cut …\n${text.slice(tailStart)}`
    truncated = true
  }
  return { text, truncated }
}

/** Claude's raw content array of an image result. */
export function isImageResult(text: string): boolean {
  const trimmed = text.trim()
  return trimmed.startsWith('[') && /"type"\s*:\s*"image"/.test(trimmed)
}

interface ExecuteResult {
  output: string
  exitCode?: number
  durationMs?: number
  truncated: boolean
}

const CLAUDE_EXIT = /^Exit code (-?\d+)$/
const AG_CREATED = /^Created At: (.*)$/
const AG_COMPLETED = /^Completed At: (.*)$/
const AG_EXIT = /^Command exited with code (-?\d+)\.?$/
const AG_OUTPUT = 'Command output:'

export function parseExecute(text: string, failed: boolean): ExecuteResult {
  const clean = cleanText(text)
  const result: ExecuteResult = { output: clean.text, truncated: clean.truncated }
  if (failed) {
    const newline = clean.text.indexOf('\n')
    const first = newline < 0 ? clean.text : clean.text.slice(0, newline)
    const exit = CLAUDE_EXIT.exec(first)
    if (exit) {
      result.exitCode = Number(exit[1])
      result.output = newline < 0 ? '' : clean.text.slice(newline + 1)
      return result
    }
  }
  if (!clean.text.startsWith('Created At: ')) return result
  const lines = clean.text.split('\n')
  const outputAt = lines.indexOf(AG_OUTPUT)
  const header = outputAt < 0 ? lines : lines.slice(0, outputAt)
  let created: string | undefined
  let completed: string | undefined
  const rest: string[] = []
  for (const line of header) {
    const c = AG_CREATED.exec(line)
    const d = AG_COMPLETED.exec(line)
    const e = AG_EXIT.exec(line)
    if (c) created = c[1]
    else if (d) completed = d[1]
    else if (e) result.exitCode = Number(e[1])
    else rest.push(line)
  }
  if (created !== undefined && completed !== undefined) {
    const ms = Date.parse(completed) - Date.parse(created)
    if (Number.isFinite(ms) && ms >= 0) result.durationMs = ms
  }
  result.output = outputAt < 0 ? rest.join('\n').trim() : lines.slice(outputAt + 1).join('\n')
  return result
}

/** Claude's `(Bash completed with no output)`, the writer's `(no output)`. */
export function isEmptyOutput(text: string): boolean {
  const trimmed = text.trim()
  return trimmed === '' || trimmed === '(no output)' || /^\((\w+ )?completed with no output\)$/.test(trimmed)
}

export type PlanStatus = 'done' | 'active' | 'pending' | 'unknown'

export interface Plan {
  done: number
  total: number
  entries: { status: PlanStatus; text: string }[]
  more: number
}

const PLAN_HEAD = /^Plan: (\d+) of (\d+) done$/
const PLAN_ENTRY = /^\[(x|>| |\?)\] (.*)$/
const PLAN_MORE = /^… and (\d+) more$/
const MARKS: Record<string, PlanStatus> = { x: 'done', '>': 'active', ' ': 'pending', '?': 'unknown' }

/** The writer's plan text: `Plan: D of N done`, then one `[x] ` line per entry. */
export function parsePlan(text: string): Plan | null {
  const normalized = text.replace(/\r\n?/g, '\n')
  if (normalized.trim() === 'The plan is empty.') return { done: 0, total: 0, entries: [], more: 0 }
  const lines = normalized.split('\n')
  const top = PLAN_HEAD.exec((lines[0] ?? '').trim())
  if (!top) return null
  const plan: Plan = { done: Number(top[1]), total: Number(top[2]), entries: [], more: 0 }
  for (const line of lines.slice(1)) {
    if (line.trim() === '') continue
    const more = PLAN_MORE.exec(line)
    if (more) {
      plan.more += Number(more[1])
      continue
    }
    if (plan.entries.length >= MAX_PLAN_ENTRIES) {
      plan.more += 1
      continue
    }
    const entry = PLAN_ENTRY.exec(line)
    plan.entries.push(
      entry
        ? { status: MARKS[entry[1] ?? '?'] ?? 'unknown', text: entry[2] ?? '' }
        : { status: 'unknown', text: line.trim() },
    )
  }
  return plan
}

interface EditDiff {
  name: string
  oldText: string
  newText: string
  /** The input keys the diff shows. */
  keys: string[]
}

/** Both sides of an edit from the agent's own input. */
export function editDiffOf(args: CallArgs): EditDiff | null {
  if (args.kind !== 'edit') return null
  const { input } = args
  let sides: [string, string, string[]] | null = null
  if (typeof input.old_string === 'string' && typeof input.new_string === 'string') {
    sides = [input.old_string, input.new_string, ['old_string', 'new_string']]
  } else if (typeof input.oldString === 'string' && typeof input.newString === 'string') {
    sides = [input.oldString, input.newString, ['oldString', 'newString']]
  } else if (typeof input.content === 'string') {
    sides = ['', input.content, ['content']]
  }
  if (!sides) return null
  const [oldText, newText, keys] = sides
  // A cut side would draw a false diff.
  if (oldText.length > MAX_FIELD_CHARS || newText.length > MAX_FIELD_CHARS) return null
  const name = firstText(input.file_path, input.path, input.filePath, args.locations[0]?.path) ?? 'file'
  return { name, oldText, newText, keys }
}
