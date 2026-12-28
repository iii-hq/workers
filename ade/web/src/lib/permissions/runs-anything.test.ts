import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { RUNS_ANYTHING, runsAnything } from './runs-anything'

const REPOSITORY = join(import.meta.dirname, '../../../../..')

/** The folder of the worker that registers a name, where it isn't called so. */
const FOLDER: Record<string, string> = {
  approval: 'approval-gate',
  claude: 'claude-code',
  coder: 'ide',
  directory: 'iii-directory',
  session: 'session-manager',
  engine: 'queue',
  iii: 'queue',
  shell: 'ide',
}
/** Registered by the engine or by a worker from another repository. */
const ELSEWHERE = ['mcp::*', 'configuration::*', 'sandbox::*']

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
