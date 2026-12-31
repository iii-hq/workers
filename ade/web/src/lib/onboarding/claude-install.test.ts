import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const fake = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload?: unknown) => Promise<unknown>>(),
  installed: new Set<string>(),
  add: vi.fn<(workers: readonly string[]) => Promise<unknown>>(),
  subscribe: vi.fn<typeof import('@/lib/observe-events').subscribeObserved>(),
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: fake.call }),
}))
vi.mock('@/lib/observe-events', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/observe-events')>()),
  subscribeObserved: fake.subscribe,
}))
vi.mock('./api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./api')>()),
  installedWorkerNames: async () => fake.installed,
  addWorkersWithProgress: fake.add,
}))
vi.mock('./functions', () => ({ awaitFunctions: async () => undefined }))

import {
  CLAUDE_INSTALL_CHANGED_FN,
  CLAUDE_INSTALL_FN,
  CLAUDE_INSTALL_LIMIT_MS,
  CLAUDE_INSTALL_SILENCE_MS,
  CLAUDE_INSTALL_STATUS_FN,
  type ClaudeInstallProgress,
  claudeCommand,
  installClaude,
  parseClaudeInstallStatus,
} from './claude-install'

const STARTED = 1_800_000_000_000
const RUNNING = {
  state: 'running',
  started_at_ms: STARTED,
  path: null,
  version: null,
  error: null,
  log: [],
}
const SUCCEEDED = {
  ...RUNNING,
  state: 'succeeded',
  started_at_ms: null,
  path: '/home/me/.local/bin/claude',
  version: '2.1.400 (Claude Code)',
}
const IDLE = { ...RUNNING, state: 'idle', started_at_ms: null }
const FAILED = {
  ...IDLE,
  state: 'failed',
  error: 'claude.ai could not be reached.',
  log: ['curl: (6) Could not resolve host: claude.ai'],
}
const GONE = Object.assign(new Error('Function not found'), {
  code: 'function_not_found',
})
const INTERRUPTED = {
  kind: 'failed',
  error: expect.stringContaining('interrupted'),
}

/** What a status read answers now. */
let read: unknown

/** `install` answers `first`, a status read answers `status` until it ends. */
function worker(first: unknown, status: unknown = RUNNING) {
  read = status
  fake.call.mockImplementation(async (id) => {
    const answer =
      id === CLAUDE_INSTALL_FN
        ? await first
        : id === CLAUDE_INSTALL_STATUS_FN
          ? await read
          : undefined
    if (answer instanceof Error) throw answer
    return answer
  })
}

/** Who observes the install now. */
const observers = new Set<(status: never) => void>()

/** The worker's events, one after the other. */
async function tell(...statuses: unknown[]) {
  // Whatever was asked before is answered first.
  await vi.advanceTimersByTimeAsync(0)
  for (const status of statuses) {
    for (const observer of observers) observer(status as never)
    await vi.advanceTimersByTimeAsync(0)
  }
}

/** The install ends: a read says so, and so does the event. */
async function finish(status: unknown) {
  read = status
  await tell(status)
}

const silence = () => vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS)

const calls = (id: string) =>
  fake.call.mock.calls.filter(([called]) => called === id).length

function run() {
  const abort = new AbortController()
  const progress: ClaudeInstallProgress[] = []
  const settled = vi.fn()
  const ended = installClaude({
    onProgress: (entry) => progress.push(entry),
    signal: abort.signal,
  })
  void ended.then(settled)
  return { abort, progress, ended, settled }
}

beforeEach(() => {
  vi.useFakeTimers({ now: STARTED })
  fake.call.mockReset()
  fake.add.mockReset().mockResolvedValue({})
  fake.installed = new Set(['provider-claude-code'])
  observers.clear()
  fake.subscribe.mockReset().mockImplementation(async (_, __, onEvent) => {
    observers.add(onEvent)
    return () => observers.delete(onEvent)
  })
})

afterEach(() => {
  const left = vi.getTimerCount()
  vi.useRealTimers()
  expect(left).toBe(0)
})

describe('parseClaudeInstallStatus', () => {
  it('reads a full status, and takes missing keys for nothing known', () => {
    expect(parseClaudeInstallStatus(SUCCEEDED)).toEqual({
      state: 'succeeded',
      startedAtMs: null,
      path: '/home/me/.local/bin/claude',
      version: '2.1.400 (Claude Code)',
      error: null,
      log: [],
    })
    expect(parseClaudeInstallStatus({ state: 'running' })).toMatchObject({
      state: 'running',
      startedAtMs: null,
      log: [],
    })
    expect(parseClaudeInstallStatus(null).state).toBe('idle')
  })
})

describe('claudeCommand', () => {
  it('is one shell word, with a leading ~/ left for the shell to expand', () => {
    for (const [path, command] of [
      ['/home/me/.local/bin/claude', '/home/me/.local/bin/claude'],
      ['~/.local/bin/claude', '~/.local/bin/claude'],
      ['/home/my user/bin/claude', "'/home/my user/bin/claude'"],
      ['~/My Apps/claude', "~/'My Apps/claude'"],
      ["/opt/Pat's Tools/bin/claude", "'/opt/Pat'\\''s Tools/bin/claude'"],
      ['/opt/a$(b);c/claude', "'/opt/a$(b);c/claude'"],
    ]) {
      expect(claudeCommand(path)).toBe(command)
    }
  })
})

describe('installClaude', () => {
  it('starts the install and follows its events until it succeeded', async () => {
    worker(RUNNING)
    const { ended, progress, settled } = run()
    await tell(RUNNING)
    expect(settled).not.toHaveBeenCalled()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    await finish(SUCCEEDED)
    expect(await ended).toEqual({
      kind: 'succeeded',
      path: '/home/me/.local/bin/claude',
      version: '2.1.400 (Claude Code)',
    })
    expect(fake.call).toHaveBeenCalledWith(
      CLAUDE_INSTALL_FN,
      {},
      expect.anything(),
    )
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    expect(fake.add).not.toHaveBeenCalled()
    expect(fake.subscribe.mock.calls[0]?.[0]).toBe(CLAUDE_INSTALL_CHANGED_FN)
    // Observed first, so that no event of the install is missed.
    expect(fake.subscribe.mock.invocationCallOrder[0]).toBeLessThan(
      fake.call.mock.invocationCallOrder[0] as number,
    )
    expect(observers.size).toBe(0)
    // The worker's own start: joining an install keeps its count.
    expect(progress.at(-1)).toEqual({
      line: 'Installing Claude Code from claude.ai to ~/.local/bin',
      since: STARTED,
    })
  })

  it('asks nothing more when Claude Code was there already', async () => {
    worker(SUCCEEDED)
    expect(await run().ended).toMatchObject({ kind: 'succeeded' })
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    expect(observers.size).toBe(0)
  })

  it('adds the worker first when it is not running, once for two callers', async () => {
    fake.installed = new Set()
    let added!: () => void
    fake.add.mockReturnValue(
      new Promise((resolve) => {
        added = () => resolve({})
      }),
    )
    worker(SUCCEEDED)
    const first = run()
    await vi.advanceTimersByTimeAsync(0)
    const second = run()
    await vi.advanceTimersByTimeAsync(0)
    expect(fake.add).toHaveBeenCalledTimes(1)
    expect(fake.add.mock.calls[0]?.[0]).toEqual(['provider-claude-code'])
    expect(first.progress.at(-1)?.line).toContain('provider-claude-code')
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
    added()
    expect(await first.ended).toMatchObject({ kind: 'succeeded' })
    expect(await second.ended).toMatchObject({ kind: 'succeeded' })
  })

  it('says why the install failed, with what the installer printed', async () => {
    worker(RUNNING)
    const { ended } = run()
    await tell(RUNNING)
    await finish(FAILED)
    expect(await ended).toEqual({
      kind: 'failed',
      error: 'claude.ai could not be reached.',
      log: ['curl: (6) Could not resolve host: claude.ai'],
    })
  })

  it('fails with the reason when the worker cannot be added', async () => {
    fake.installed = new Set()
    fake.add.mockRejectedValue(new Error('compose failed'))
    expect(await run().ended).toEqual({
      kind: 'failed',
      error: 'compose failed',
      log: [],
    })
    expect(fake.call).not.toHaveBeenCalled()
  })

  it('is unavailable from a worker without the function', async () => {
    worker(GONE)
    expect(await run().ended).toEqual({ kind: 'unavailable' })
    expect(observers.size).toBe(0)
  })

  it('takes idle while following for an interrupted install', async () => {
    worker(RUNNING)
    const { ended } = run()
    await tell(RUNNING)
    await finish(IDLE)
    expect(await ended).toMatchObject(INTERRUPTED)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
  })

  it.each([
    ['idle', IDLE],
    ['the end of an older install', FAILED],
  ])('is not ended by %s told before install answered', async (_, old) => {
    let answer!: (status: unknown) => void
    worker(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const { ended, settled } = run()
    await tell(old)
    answer(RUNNING)
    await tell(RUNNING)
    expect(settled).not.toHaveBeenCalled()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    await finish(SUCCEEDED)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
  })

  it.each([
    ['idle', IDLE],
    ['the end of an older install', FAILED],
  ])('is not ended by %s told late, after install answered', async (_, old) => {
    worker(RUNNING)
    const { ended, progress, settled } = run()
    // Before this install's own running, and after it.
    await tell(old, RUNNING, old)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(2)
    expect(settled).not.toHaveBeenCalled()
    expect(progress.at(-1)).toEqual({
      line: 'Installing Claude Code from claude.ai to ~/.local/bin',
      since: STARTED,
    })
    await finish(SUCCEEDED)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(3)
  })

  it.each([
    ['success', SUCCEEDED],
    ['idle', IDLE],
  ])('is interrupted by %s when the worker is gone', async (_, event) => {
    worker(RUNNING, GONE)
    const { ended } = run()
    await tell(RUNNING, event)
    expect(await ended).toMatchObject(INTERRUPTED)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
  })

  it.each([
    ['the end of an older install', FAILED],
    ['success', SUCCEEDED],
    ['idle', IDLE],
  ])(
    'does not believe %s when the read fails, and reads again after a silence',
    async (_, event) => {
      worker(RUNNING, new Error('timeout'))
      const { ended, settled } = run()
      await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS - 1)
      await tell(RUNNING, event)
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
      // The silence starts again at the read that failed.
      await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS - 1)
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
      expect(settled).not.toHaveBeenCalled()
      read = SUCCEEDED
      await vi.advanceTimersByTimeAsync(1)
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(2)
      expect(await ended).toMatchObject({ kind: 'succeeded' })
    },
  )

  it('reads again after a silence when the end, told late, cannot be read', async () => {
    worker(RUNNING)
    const { ended, settled } = run()
    await tell(RUNNING)
    await silence()
    read = new Error('timeout')
    await tell(SUCCEEDED)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(2)
    expect(settled).not.toHaveBeenCalled()
    read = SUCCEEDED
    await silence()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(3)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
  })

  it('arms no silence for a read that fails after the end', async () => {
    worker(RUNNING)
    const { ended, abort } = run()
    await tell(RUNNING)
    let fail!: (error: Error) => void
    read = new Promise((_, reject) => {
      fail = reject
    })
    await tell(FAILED)
    abort.abort()
    expect(await ended).toBeNull()
    fail(new Error('timeout'))
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.getTimerCount()).toBe(0)
  })

  it.each([
    ['ends with an install that ended', SUCCEEDED, { kind: 'succeeded' }],
    ['is interrupted when the worker knows of none', IDLE, INTERRUPTED],
    ['is interrupted when the worker is gone', GONE, INTERRUPTED],
    [
      'says it cannot follow one that runs without an event',
      RUNNING,
      { kind: 'failed', error: expect.stringContaining('in the background') },
    ],
  ])('reads the status once after a silence: %s', async (_, says, outcome) => {
    worker(RUNNING, says)
    const { ended, settled } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS - 1)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    expect(settled).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    expect(await ended).toMatchObject(outcome)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    expect(observers.size).toBe(0)
  })

  it.each([
    ['still runs, after an event', [RUNNING], RUNNING],
    ['cannot be read', [], new Error('timeout')],
  ])(
    'goes on waiting for events, and reads no more, when it %s',
    async (_, told, says) => {
      worker(RUNNING, says)
      const { ended, settled } = run()
      await tell(...told)
      await silence()
      await silence()
      await silence()
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
      expect(settled).not.toHaveBeenCalled()
      // Only the last timer, and no second one after another silence.
      expect(vi.getTimerCount()).toBe(1)
      await tell(RUNNING)
      await silence()
      expect(vi.getTimerCount()).toBe(1)
      await finish(SUCCEEDED)
      expect(await ended).toMatchObject({ kind: 'succeeded' })
    },
  )

  it.each([
    ['ends with an install that ended', SUCCEEDED, { kind: 'succeeded' }],
    ['is interrupted when it still runs', RUNNING, INTERRUPTED],
    ['is interrupted when the worker knows of none', IDLE, INTERRUPTED],
    ['is interrupted when nothing answers', new Error('timeout'), INTERRUPTED],
  ])(
    "reads once more at the worker's own limit: %s",
    async (_, says, outcome) => {
      // This page's clock is an hour ahead of the worker's: it is not compared.
      vi.setSystemTime(STARTED + 3_600_000)
      worker(RUNNING)
      const { ended, settled } = run()
      await tell(RUNNING)
      await silence()
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
      read = says
      await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_LIMIT_MS + 30_000 - 1)
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
      expect(settled).not.toHaveBeenCalled()
      await vi.advanceTimersByTimeAsync(1)
      expect(settled).toHaveBeenCalledTimes(1)
      expect(await ended).toMatchObject(outcome)
      expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(2)
      expect(vi.getTimerCount()).toBe(0)
      expect(observers.size).toBe(0)
    },
  )

  it('counts an event told before install answered as one that arrived', async () => {
    let answer!: (status: unknown) => void
    worker(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const { ended, settled } = run()
    await tell(IDLE, RUNNING)
    answer(RUNNING)
    await silence()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    expect(settled).not.toHaveBeenCalled()
    await finish(SUCCEEDED)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
  })

  it('starts the silence again at each running event', async () => {
    worker(RUNNING)
    const { ended } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS - 1)
    await tell(RUNNING)
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS - 1)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    await vi.advanceTimersByTimeAsync(1)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    await finish(SUCCEEDED)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
  })

  it('waits for nothing more when a read answers after the end', async () => {
    worker(RUNNING)
    const { ended } = run()
    await tell(RUNNING)
    let answer!: (status: unknown) => void
    read = new Promise((resolve) => {
      answer = resolve
    })
    await silence()
    await finish(SUCCEEDED)
    expect(await ended).toMatchObject({ kind: 'succeeded' })
    answer(RUNNING)
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.getTimerCount()).toBe(0)
  })

  it.each([
    ['its end', SUCCEEDED, { kind: 'succeeded' }],
    [
      'nothing',
      new Error('timeout'),
      { kind: 'failed', error: expect.stringContaining('in the background') },
    ],
  ])(
    'installs without live events, and the one read says %s',
    async (_, says, outcome) => {
      fake.subscribe.mockRejectedValue(new Error('cannot observe'))
      worker(RUNNING, says)
      const { ended } = run()
      await silence()
      expect(await ended).toMatchObject(outcome)
      expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    },
  )

  it('stops following once its caller went away', async () => {
    worker(RUNNING)
    const { abort, ended, progress } = run()
    await tell(RUNNING)
    expect(observers.size).toBe(1)
    abort.abort()
    expect(await ended).toBeNull()
    expect(observers.size).toBe(0)
    const told = progress.length
    await silence()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
    expect(progress).toHaveLength(told)
  })

  it('stops following a caller that left before install answered', async () => {
    worker(new Promise(() => undefined))
    const { abort, ended } = run()
    await tell()
    expect(observers.size).toBe(1)
    abort.abort()
    expect(await ended).toBeNull()
    expect(observers.size).toBe(0)
  })

  it('starts nothing for a caller that left at once', async () => {
    fake.installed = new Set()
    worker(SUCCEEDED)
    const { abort, ended } = run()
    abort.abort()
    await vi.advanceTimersByTimeAsync(0)
    expect(await ended).toBeNull()
    expect(fake.add).not.toHaveBeenCalled()
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
  })
})
