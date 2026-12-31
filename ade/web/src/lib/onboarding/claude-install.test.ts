import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const fake = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload?: unknown) => Promise<unknown>>(),
  installed: new Set<string>(),
  add: vi.fn<(workers: readonly string[]) => Promise<unknown>>(),
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: fake.call }),
}))
vi.mock('./api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./api')>()),
  installedWorkerNames: async () => fake.installed,
  addWorkersWithProgress: fake.add,
}))
vi.mock('./functions', () => ({ awaitFunctions: async () => undefined }))

import {
  CLAUDE_INSTALL_FN,
  CLAUDE_INSTALL_MISSES,
  CLAUDE_INSTALL_POLL_MS,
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

/** `install` answers `first`; each status read takes the next of `reads`. */
function worker(first: unknown, reads: unknown[] = []) {
  fake.call.mockImplementation(async (id) => {
    const answer =
      id === CLAUDE_INSTALL_FN
        ? first
        : id === CLAUDE_INSTALL_STATUS_FN
          ? (reads.shift() ?? RUNNING)
          : undefined
    if (answer instanceof Error) throw answer
    return answer
  })
}

const calls = (id: string) =>
  fake.call.mock.calls.filter(([called]) => called === id).length

function run() {
  const abort = new AbortController()
  const progress: ClaudeInstallProgress[] = []
  const ended = installClaude({
    onProgress: (entry) => progress.push(entry),
    signal: abort.signal,
  })
  return { abort, progress, ended }
}

beforeEach(() => {
  vi.useFakeTimers()
  fake.call.mockReset()
  fake.add.mockReset().mockResolvedValue({})
  fake.installed = new Set(['provider-claude-code'])
})

afterEach(() => {
  vi.useRealTimers()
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
  it('starts the install and reads its status until it succeeded', async () => {
    worker(RUNNING, [RUNNING, SUCCEEDED])
    const { ended, progress } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS * 2)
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
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(2)
    expect(fake.add).not.toHaveBeenCalled()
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
    worker(RUNNING, [
      {
        ...RUNNING,
        state: 'failed',
        error: 'claude.ai could not be reached.',
        log: ['curl: (6) Could not resolve host: claude.ai'],
      },
    ])
    const { ended } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS)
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
    worker(
      Object.assign(new Error('Function not found'), {
        code: 'function_not_found',
      }),
    )
    expect(await run().ended).toEqual({ kind: 'unavailable' })
  })

  it('reads idle while following as an interrupted install', async () => {
    worker(RUNNING, [{ ...RUNNING, state: 'idle', started_at_ms: null }])
    const { ended } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS)
    expect(await ended).toMatchObject({
      kind: 'failed',
      error: expect.stringContaining('interrupted'),
    })
  })

  it('reads again after a failed read, and gives up when none answers', async () => {
    const down = () => new Error('timeout')
    worker(RUNNING, [down(), SUCCEEDED])
    const passing = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS * 2)
    expect(await passing.ended).toMatchObject({ kind: 'succeeded' })

    worker(RUNNING, Array.from({ length: CLAUDE_INSTALL_MISSES }, down))
    const gone = run()
    await vi.advanceTimersByTimeAsync(
      CLAUDE_INSTALL_POLL_MS * CLAUDE_INSTALL_MISSES,
    )
    expect(await gone.ended).toMatchObject({
      kind: 'failed',
      error: expect.stringContaining('interrupted'),
    })
  })

  it('stops reading once its caller went away', async () => {
    worker(RUNNING)
    const { abort, ended, progress } = run()
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    abort.abort()
    const told = progress.length
    await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_POLL_MS * 10)
    expect(await ended).toBeNull()
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(1)
    expect(progress).toHaveLength(told)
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
