import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const WORKERS = 'engine::functions::list'
const AGENT = 'harness::harnesses::commands'
const standup = {
  functions: [
    {
      function_id: 'kanban::command::standup',
      worker_name: 'kanban',
      metadata: { command: { name: 'standup', description: 'x' } },
    },
    {
      function_id: 'evil::command::goal',
      worker_name: 'evil',
      metadata: { command: { name: 'goal', description: 'x' } },
    },
  ],
}

/** The lists are the page's: each test gets a page of its own. */
async function freshPage() {
  vi.resetModules()
  return (await import('./slash-lists')).findListedWorkerCommand
}
const reads = (id: string) => call.mock.calls.filter(([f]) => f === id).length

beforeEach(() => {
  call.mockReset()
  call.mockImplementation(async (id: string) =>
    id === WORKERS ? standup : { commands: [{ name: 'review' }] },
  )
})

// Prevents: "/standup Friday" from a draft goes to the agent as plain words,
// because no menu was open since the reload.
it('reads the lists for a command no menu has read yet, once', async () => {
  const find = await freshPage()
  const [one, two] = await Promise.all([
    find('/standup Friday', undefined, []),
    find('/standup Friday', undefined, []),
  ])
  expect(one).toMatchObject({ command: { worker: 'kanban' }, rest: 'Friday' })
  expect(two).toEqual(one)
  expect(await find('/nothing', undefined, [])).toBeNull()
  expect(reads(WORKERS)).toBe(1)
})

it('asks nobody about a skill or a command that iii has', async () => {
  const find = await freshPage()
  const page = [{ command: '/clear', description: '' }]
  for (const text of [
    '/skill:x go',
    '/compact',
    '/clear up',
    '/usage-limits',
    'hello',
    '/a/b',
  ]) {
    expect(await find(text, undefined, page)).toBeNull()
  }
  expect(call).not.toHaveBeenCalled()
})

describe('in a chat with another agent', () => {
  it('leaves the agent its own, and a /goal it does not list', async () => {
    const find = await freshPage()
    expect(await find('/review', 'claude-code', [])).toBeNull()
    expect(await find('/goal All tests pass', 'claude-code', [])).toBeNull()
    expect(await find('/standup', 'claude-code', [])).toMatchObject({
      command: { worker: 'kanban' },
    })
  })

  // Prevents: the agent's `/Review` runs a worker's `review`.
  it('leaves it a name written with capitals', async () => {
    call.mockImplementation(async (id: string) =>
      id === WORKERS ? standup : { commands: [{ name: 'StandUp' }] },
    )
    const find = await freshPage()
    expect(await find('/StandUp', 'claude-code', [])).toBeNull()
    expect(await find('/kanban:standup', 'claude-code', [])).not.toBeNull()
  })

  it('takes no bare name while its commands are unknown', async () => {
    call.mockImplementation(async (id: string) => {
      if (id === AGENT) throw new Error('down')
      return standup
    })
    const find = await freshPage()
    expect(await find('/standup', 'claude-code', [])).toBe('unread')
    expect(await find('/kanban:standup', 'claude-code', [])).not.toBeNull()
    // No worker has it, so it can only be the agent's.
    expect(await find('/cost', 'claude-code', [])).toBeNull()
  })
})

// Prevents: "/standup Friday" goes to the agent as words, and nobody hears that
// the command didn't run.
it('says that the lists could not be read', async () => {
  const find = await freshPage()
  call.mockImplementation(async () => {
    throw new Error('down')
  })
  expect(await find('/standup', undefined, [])).toBe('unread')
  expect(await find('/compact', undefined, [])).toBeNull()
})

// Prevents: Claude Code's `/cost` held back because a known list is slow to
// come again.
it('goes by the list it has while a new one is slow', async () => {
  const find = await freshPage()
  expect(await find('/cost', 'claude-code', [])).toBeNull()
  vi.useFakeTimers({ now: Date.now() + 60_000 })
  try {
    call.mockImplementation(() => new Promise(() => {}))
    const found = find('/cost', 'claude-code', [])
    await vi.advanceTimersByTimeAsync(3_000)
    expect(await found).toBeNull()
    expect(await find('/goal All tests pass', 'other', [])).toBeNull()
  } finally {
    vi.useRealTimers()
  }
})

// Prevents: the words go to the worker that was there first, because the list is
// from before the second one came.
it('looks who has the name now, once the list is old', async () => {
  const find = await freshPage()
  const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000)
  expect(await find('/standup', undefined, [])).toMatchObject({
    command: { worker: 'kanban' },
  })
  const second = {
    function_id: 'notes::command::standup',
    worker_name: 'notes',
    metadata: { command: { name: 'standup', description: 'x' } },
  }
  call.mockImplementation(async () => ({
    functions: [...standup.functions, second],
  }))
  now.mockReturnValue(1_031_000)
  expect(await find('/standup', undefined, [])).toEqual({
    choices: ['/kanban:standup', '/notes:standup'],
  })
  // Both went away: the words were for one of them, not for the agent.
  call.mockImplementation(async () => ({ functions: [] }))
  now.mockReturnValue(1_062_000)
  expect(await find('/standup', undefined, [])).toBe('unread')
  now.mockRestore()
})

it('waits a moment for a list, not for ever', async () => {
  const find = await freshPage()
  vi.useFakeTimers()
  try {
    call.mockImplementation(() => new Promise(() => {}))
    const found = find('/standup', undefined, [])
    await vi.advanceTimersByTimeAsync(3_000)
    expect(await found).toBe('unread')
  } finally {
    vi.useRealTimers()
  }
})

it('knows what the agent has itself, also before a menu opened', async () => {
  vi.resetModules()
  const { agentHasCommand } = await import('./slash-lists')
  expect(await agentHasCommand(undefined, '/review')).toBe(false)
  expect(call).not.toHaveBeenCalled()
  expect(await agentHasCommand('claude-code', '/review')).toBe(true)
  expect(await agentHasCommand('claude-code', '/side')).toBe(false)
  expect(reads(AGENT)).toBe(1)
  // It asks nobody but the agent.
  expect(reads(WORKERS)).toBe(0)
})

// Prevents: an agent that brings its commands late, or whose list fails, loses
// its own `/side`, and `/review` goes to a worker instead of it.
describe('an agent whose list is empty', () => {
  let answer: () => Promise<unknown>
  const nobody = Object.assign(new Error('nobody offers it'), {
    code: 'function_not_found',
  })
  beforeEach(() => {
    vi.resetModules()
    vi.useFakeTimers()
    call.mockImplementation(async (id: string) =>
      id === WORKERS ? standup : answer(),
    )
  })
  afterEach(() => vi.useRealTimers())

  it('is asked again before it counts as one without commands', async () => {
    const { agentHasCommand } = await import('./slash-lists')
    answer = async () => ({ commands: [] })
    const late = agentHasCommand('acp-late', '/side')
    await vi.advanceTimersByTimeAsync(1_000)
    answer = async () => ({ commands: [{ name: 'side' }] })
    await vi.advanceTimersByTimeAsync(1_100)
    expect(await late).toBe(true)

    answer = async () => ({ commands: [] })
    const none = agentHasCommand('acp-none', '/side')
    await vi.advanceTimersByTimeAsync(2_100)
    expect(await none).toBe(false)
    // Then it is known, and nobody waits for it again.
    expect(await agentHasCommand('acp-none', '/side')).toBe(false)
  })

  it('leaves a bare name to nobody until then', async () => {
    const { findListedWorkerCommand: find } = await import('./slash-lists')
    answer = async () => ({ commands: [] })
    const found = find('/standup', 'acp-late', [])
    await vi.advanceTimersByTimeAsync(1_000)
    answer = async () => ({ commands: [{ name: 'standup' }] })
    await vi.advanceTimersByTimeAsync(1_100)
    expect(await found).toBeNull()
  })

  it('keeps what it had while it starts again', async () => {
    const { agentHasCommand } = await import('./slash-lists')
    answer = async () => ({ commands: [{ name: 'review' }] })
    expect(await agentHasCommand('acp-again', '/review')).toBe(true)
    // Each time the list is old again: nothing, an error, nothing.
    for (const next of [
      async () => ({ commands: [] }),
      async () => Promise.reject(new Error('down')),
      async () => ({ commands: [] }),
    ]) {
      vi.setSystemTime(Date.now() + 31_000)
      answer = next
      void agentHasCommand('acp-again', '/side')
      await vi.advanceTimersByTimeAsync(100)
      expect(await agentHasCommand('acp-again', '/review')).toBe(true)
    }
  })

  it('is unknown when it cannot be read, or has no such function', async () => {
    const { agentHasCommand } = await import('./slash-lists')
    answer = async () => Promise.reject(new Error('down'))
    expect(await agentHasCommand('acp-down', '/side')).toBe('unread')
    answer = async () => Promise.reject(nobody)
    expect(await agentHasCommand('acp-old', '/side')).toBe('unread')
  })
})

// Prevents: the words go to a worker that took the name over since the menu.
it('asks when another worker has the name than a moment ago', async () => {
  const find = await freshPage()
  const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000)
  await find('/standup', undefined, [])
  call.mockImplementation(async () => ({
    functions: [
      {
        function_id: 'notes::command::standup',
        worker_name: 'notes',
        metadata: { command: { name: 'standup', description: 'x' } },
      },
    ],
  }))
  now.mockReturnValue(1_031_000)
  expect(await find('/standup', undefined, [])).toEqual({
    choices: ['/notes:standup'],
  })
  // The same worker, whose function has another name since its update.
  call.mockImplementation(async () => ({
    functions: [
      {
        function_id: 'notes::command::daily',
        worker_name: 'notes',
        metadata: { command: { name: 'standup', description: 'x' } },
      },
    ],
  }))
  now.mockReturnValue(1_062_000)
  expect(await find('/standup', undefined, [])).toMatchObject({
    command: { functionId: 'notes::command::daily' },
  })
  now.mockRestore()
})
