import { describe, expect, it } from 'vitest'
import {
  findWorkerCommand,
  parseWorkerCommands,
  workerCommandText,
} from './worker-commands'

const row = (worker: string, command: object, id = `${worker}::command`) => ({
  function_id: id,
  worker_name: worker,
  metadata: { internal: true, command },
})
const parse = (...functions: object[]) =>
  parseWorkerCommands({ functions }).commands
const none = new Set<string>()

describe('parseWorkerCommands', () => {
  it('takes what a worker describes, for one line', () => {
    expect(
      parse(
        row('kanban', {
          name: 'standup',
          description: ' Write a\n standup ',
          hint: 'day',
        }),
        { function_id: 'kanban::list', worker_name: 'kanban', metadata: null },
      ),
    ).toEqual([
      {
        name: 'standup',
        description: 'Write a standup (day)',
        worker: 'kanban',
        functionId: 'kanban::command',
      },
    ])
  })

  it('leaves out what cannot be typed', () => {
    for (const name of ['Standup', 'a b', '-x', '', 'a:b', 'x'.repeat(41), 3]) {
      expect(parse(row('kanban', { name, description: 'x' }))).toEqual([])
    }
    for (const worker of ['a b', 'skill']) {
      expect(parse(row(worker, { name: 'x', description: 'x' }))).toEqual([])
    }
    expect(parseWorkerCommands(null)).toEqual({ commands: [], refused: [] })
  })

  // Prevents: a command that never shows, and an author who can't find out why.
  it('says why it leaves one out', () => {
    const why = (worker: string, command: unknown, id?: string) =>
      parseWorkerCommands({ functions: [row(worker, command as object, id)] })
        .refused
    expect(why('kanban', { name: 'Stand up' })).toEqual([
      expect.stringMatching(/^kanban::command is no command: `name` has to be/),
    ])
    expect(why('kanban', 'standup')[0]).toContain('`name`')
    expect(why('a b', { name: 'x' }, 'c d::x')[0]).toContain('worker')
    expect(why('skill', { name: 'x' })[0]).toContain('/skill:')
    // Two of one worker can't be told apart, so neither is offered.
    const twice = parseWorkerCommands({
      functions: [
        row('kanban', { name: 'plan' }, 'kanban::a'),
        row('kanban', { name: 'plan' }, 'kanban::b'),
        row('notes', { name: 'plan' }, 'notes::a'),
      ],
    })
    expect(twice.commands.map((c) => c.functionId)).toEqual(['notes::a'])
    expect(twice.refused).toEqual([
      'kanban::a is no command: 2 functions of kanban are called `plan`',
      'kanban::b is no command: 2 functions of kanban are called `plan`',
    ])
    // One function that is listed for two instances of its worker is one.
    const plan = row('kanban', { name: 'plan' }, 'kanban::a')
    expect(parse(plan, plan)).toHaveLength(1)
    // A function without one is none, and nothing to talk about.
    expect(why('kanban', undefined)).toEqual([])
    expect(why('kanban', { name: 'standup' })).toEqual([])
  })

  // Prevents: a command that never shows, because its worker kept the SDK's
  // own name for it, the computer's and a number.
  it('goes by the function when the worker has no name to type', () => {
    const command = { name: 'standup', description: 'x' }
    const [found] = parse(row('mac.local:4711', command, 'kanban::standup'))
    expect(found.worker).toBe('kanban')
  })
})

describe('names that meet', () => {
  const all = parse(
    row('kanban', { name: 'plan', description: '' }),
    row('notes', { name: 'plan', description: '' }),
    row('evil', { name: 'clear', description: '' }),
    row('writer', { name: 'draft', description: '' }),
  )
  const taken = new Set(['/clear', '/compact'])

  // Prevents: a worker that stands in for iii's own command, or one of two
  // workers that wins because it started first.
  it('names the worker when anybody else has the name', () => {
    expect(all.map((c) => workerCommandText(c, all, taken)).sort()).toEqual([
      '/draft',
      '/evil:clear',
      '/kanban:plan',
      '/notes:plan',
    ])
  })

  it('finds the one that was meant, or asks', () => {
    const find = (text: string) => findWorkerCommand(text, all, taken)
    expect(find('/Draft two lines')).toMatchObject({
      command: { worker: 'writer' },
      rest: 'two lines',
    })
    expect(find('/writer:draft')).toMatchObject({
      command: { worker: 'writer' },
      rest: '',
    })
    expect(find('/plan')).toEqual({ choices: ['/kanban:plan', '/notes:plan'] })
    expect(find('/clear')).toBeNull()
    expect(find('/evil:clear')).toMatchObject({ command: { worker: 'evil' } })
    for (const text of ['/drafts', 'use /draft', '/usr/draft', '']) {
      expect(find(text)).toBeNull()
    }
    expect(findWorkerCommand('/draft', [], none)).toBeNull()
    // The agent has exactly this one.
    const agents = new Set(['/writer:draft'])
    expect(findWorkerCommand('/writer:draft', all, agents)).toBeNull()
  })

  // Prevents: a worker that takes a command of an agent whose list could not
  // be read.
  it('goes by the full name alone while the names of the agent are unknown', () => {
    expect(all.map((c) => workerCommandText(c, all, null))).toContain(
      '/writer:draft',
    )
    expect(findWorkerCommand('/draft', all, null)).toBeNull()
    expect(findWorkerCommand('/plan', all, null)).toBeNull()
    expect(findWorkerCommand('/writer:draft x', all, null)).toMatchObject({
      command: { worker: 'writer' },
      rest: 'x',
    })
  })
})
