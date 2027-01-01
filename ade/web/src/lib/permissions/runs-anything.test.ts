import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { RUNS_ANYTHING, runsAnything } from './runs-anything'

const REPOSITORY = join(import.meta.dirname, '../../../../..')

/** The folder of the worker that registers a name, where it isn't called so. */
const FOLDER: Record<string, string> = {
  approval: 'approval-gate',
  claude: 'claude-code',
  'claude-code': 'provider-claude-code',
  coder: 'ide',
  directory: 'iii-directory',
  session: 'session-manager',
  engine: 'queue',
  iii: 'queue',
  shell: 'ide',
}
/** Registered by the engine or by a worker from another repository. */
const ELSEWHERE = ['mcp::*', 'configuration::*', 'sandbox::*', 'queue::enqueue']

function source(folder: string): string {
  return readdirSync(join(REPOSITORY, folder, 'src'), {
    recursive: true,
    encoding: 'utf8',
  })
    .filter((file) => /\.(rs|ts|py)$/.test(file) && !/test/.test(file))
    .map((file) => readFileSync(join(REPOSITORY, folder, 'src', file), 'utf8'))
    .join('\n')
}

describe('functions that run whatever they are given', () => {
  it.each(RUNS_ANYTHING.filter((name) => !ELSEWHERE.includes(name)))(
    '%s is a name its worker has',
    (name) => {
      const worker = name.split('::')[0]
      const quoted = name.endsWith('*')
        ? new RegExp(`["'\`]${name.slice(0, -1)}[a-z]`)
        : new RegExp(`["'\`]${name}["'\`]`)
      expect(source(FOLDER[worker] ?? worker)).toMatch(quoted)
    },
  )

  it('hold every write the state worker tells its watchers of', () => {
    const watchers = readFileSync(
      join(REPOSITORY, 'state/src/watchers.rs'),
      'utf8',
    )
    const writes = watchers.match(/\[\n(\s+"state::[a-z-]+",\n)+/)?.[0]
    const names = [...(writes ?? '').matchAll(/"(.+)"/g)].map(([, id]) => id)
    expect(names.length).toBeGreaterThan(2)
    expect(names.filter((id) => !runsAnything(id))).toEqual([])
  })

  // A new function that takes a command, a prompt or another function's name is
  // red here until somebody puts it on the list, or below with the reason.
  it('hold every function whose arguments say what to do', () => {
    const TELLS =
      /^(command|commands|cmd|code|script|sql|statements?|expression|js|javascript|program|functions?|function_id|prompt|system_prompt|instructions|goal|task|steps|argv|args|arguments|payload|shell)$/
    const NOT_ONE: Record<string, string> = {
      'browser::handoff': 'what the person reads who takes over',
      'context::assemble': 'puts a prompt together and runs nothing',
      'context::count-tokens': 'counts',
      'harness::compact': 'a summary of the chat itself',
      'harness::limits::check': 'says what the limits say of a command',
      'iii-cloud::problem::skip': "a problem's code",
      'router::chat': 'an answer of a model, which calls nothing by itself',
      'router::complete': 'the same',
      'router::count_tokens': 'counts',
      'router::draft': 'a short text',
      'router::talk': 'an answer of a model, spoken',
      'router::transcribe': 'words from sound',
    }
    const telling: string[] = []
    let functions = 0
    for (const folder of readdirSync(REPOSITORY)) {
      const schemas = join(REPOSITORY, folder, 'tests/golden/schemas')
      if (!existsSync(schemas)) continue
      for (const file of readdirSync(schemas)) {
        const { function_id: id, request_schema: request } = JSON.parse(
          readFileSync(join(schemas, file), 'utf8'),
        )
        if (typeof id !== 'string') continue
        functions += 1
        // Events, and what only the router calls.
        if (/::on[-_]/.test(id) || id.startsWith('provider::')) continue
        if (Object.keys(request?.properties ?? {}).some((k) => TELLS.test(k)))
          telling.push(id)
      }
    }
    expect(functions).toBeGreaterThan(900)
    expect(
      telling.filter((id) => !runsAnything(id) && !(id in NOT_ONE)),
      'Does it do whatever it is given? Then it belongs in RUNS_ANYTHING.',
    ).toEqual([])
    // No reason outlives its function.
    expect(Object.keys(NOT_ONE).filter((id) => !telling.includes(id))).toEqual(
      [],
    )
  })

  it.each([
    'shell::pty::write',
    'code-runner::eval',
    'sandbox-code-runner::register_function',
    'tmux::sessions::list',
    'claude::run',
    'sandbox-libkrun::exec',
    'database::query',
    'queue::publish',
    'pi::steer',
    'cursor::start',
    'configuration::set',
    'approval::resolve',
  ])('%s is one', (id) => expect(runsAnything(id)).toBe(true))

  it.each([
    'shell::fs::read',
    'shell::executor',
    'my::shell::exec',
    'browser::open',
    'fp::pipeline',
    'state::get',
    'database::describeSchema',
    'iii-cloud::status',
    'cursor::status',
  ])('%s is none', (id) => expect(runsAnything(id)).toBe(false))
})
