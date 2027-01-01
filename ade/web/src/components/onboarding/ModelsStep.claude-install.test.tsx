// @vitest-environment jsdom
import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  CLAUDE_INSTALL_FN,
  CLAUDE_INSTALL_SILENCE_MS,
  CLAUDE_INSTALL_STATUS_FN,
} from '@/lib/onboarding/claude-install'
import type { ToolScan } from '@/lib/onboarding/plan'
import { ProviderChooser } from './ModelsStep'
import type { OnboardingController } from './use-onboarding'

/* The engine as a fake: nothing is installed here, no worker is added. */
const fake = vi.hoisted(() => ({
  call: vi.fn<(id: string) => Promise<unknown>>(),
  add: vi.fn<(workers: readonly string[]) => Promise<unknown>>(),
  installed: new Set<string>(),
  observers: new Set<(status: unknown) => void>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: fake.call }),
}))
vi.mock('@/lib/observe-events', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/observe-events')>()),
  subscribeObserved: async (
    _: string,
    __: unknown,
    onEvent: (status: unknown) => void,
  ) => {
    fake.observers.add(onEvent)
    return () => fake.observers.delete(onEvent)
  },
}))
vi.mock('@/lib/onboarding/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/onboarding/api')>()),
  installedWorkerNames: async () => fake.installed,
  addWorkersWithProgress: fake.add,
}))
vi.mock('@/lib/onboarding/functions', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/onboarding/functions')>()),
  awaitFunctions: async () => undefined,
}))
vi.mock('@/lib/registry-search', () => ({
  readRegistrySearch: async () => 'disabled',
}))

const COMMAND = 'curl -fsSL https://claude.ai/install.sh | bash'
const INSTALLING = 'Installing Claude Code from claude.ai to ~/.local/bin'
const NOW = 1_800_000_000_000

const MISSING: ToolScan = {
  id: 'claude-code',
  name: 'Claude Code',
  installed: false,
  signed_in: false,
  provider_worker: 'provider-claude-code',
}
const SIGNED_OUT: ToolScan = {
  ...MISSING,
  installed: true,
  binary_path: '~/.local/bin/claude',
}
const CODEX_MISSING: ToolScan = {
  ...MISSING,
  id: 'codex',
  name: 'Codex',
  provider_worker: 'provider-openai-codex',
}

function status(state: string, more: Record<string, unknown> = {}) {
  return {
    state,
    started_at_ms: state === 'running' ? NOW - 65_000 : null,
    path: null,
    version: null,
    error: null,
    log: [],
    ...more,
  }
}

/** What `install` answers. */
let start: unknown
/** What a status read answers: the last status the worker told. */
let told: unknown

/** The worker's event, to whoever follows the install. */
const tell = (event: unknown) =>
  act(async () => {
    told = event
    for (const observer of fake.observers) observer(event)
  })

const calls = (id: string) =>
  fake.call.mock.calls.filter(([called]) => called === id).length

let container: HTMLDivElement
let root: Root
const refresh = vi.fn(async () => undefined)
const reread = vi.fn(async () => undefined)

function step(tools: ToolScan[], rejected: string[]) {
  const onboarding = {
    snapshot: {
      tools,
      toolsError: null,
      providers: [],
      providersError: null,
      judgeProvider: null,
      judgeKeyless: new Set<string>(),
      detections: null,
      envFile: '.env',
      installed: new Set(['llm-router']),
      consoleConfig: null,
      browser: null,
      browserError: null,
      waitingFor: [],
    },
    scanning: false,
    refresh,
    reread,
    activity: [],
    running: null,
    run: async () => true,
    signInNeeded: new Set(rejected),
    skipStep: () => undefined,
  } as unknown as OnboardingController
  return (
    <StrictMode>
      <ProviderChooser
        onboarding={onboarding}
        onBack={() => undefined}
        onNext={() => undefined}
      />
    </StrictMode>
  )
}

const render = (tools: ToolScan[], rejected: string[] = []) =>
  act(async () => root.render(step(tools, rejected)))

const tick = (title: string) =>
  act(async () =>
    container
      .querySelector<HTMLInputElement>(`input[aria-label="Connect ${title}"]`)
      ?.click(),
  )

const button = (text: string) =>
  [...container.querySelectorAll('button')].find(
    (entry) => entry.textContent === text,
  )
const retry = () => button('Try again')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: NOW })
  fake.installed = new Set(['provider-claude-code'])
  fake.add.mockReset().mockResolvedValue({})
  refresh.mockClear()
  reread.mockClear()
  start = status('running')
  fake.observers.clear()
  fake.call.mockReset().mockImplementation(async (id) => {
    if (id === CLAUDE_INSTALL_STATUS_FN) return told
    if (id !== CLAUDE_INSTALL_FN) return undefined
    if (start instanceof Error) throw start
    // The worker tells its observers of the run it starts, then answers.
    told = start
    for (const observer of fake.observers) observer(start)
    return start
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('ModelsStep installing Claude Code', () => {
  it('installs it once it is ticked, and says so with the time elapsed', async () => {
    await render([MISSING])
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
    await tick('Claude Code')
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    const line = [...container.querySelectorAll('[role="status"]')].find(
      (entry) => entry.textContent === INSTALLING,
    )
    // Counted from the worker's start, and out of what is announced.
    expect(line?.parentElement?.textContent).toContain('(1m 05s)')
    expect(container.textContent).not.toContain(COMMAND)
    expect(container.textContent).not.toContain('then type /login')
    // Neither the row nor the footer asks for what the ADE is doing.
    expect(container.textContent).toContain(
      'Sign in once it is installed to use your Claude',
    )
    expect(container.textContent).toContain('Finish setting up Claude Code')
    expect(container.textContent).not.toContain('then scan again')
  })

  it('adds the worker before it calls it', async () => {
    fake.installed = new Set()
    let added!: () => void
    fake.add.mockReturnValue(
      new Promise((resolve) => {
        added = () => resolve({})
      }),
    )
    await render([MISSING])
    await tick('Claude Code')
    expect(fake.add).toHaveBeenCalledTimes(1)
    expect(fake.add.mock.calls[0]?.[0]).toEqual(['provider-claude-code'])
    expect(container.textContent).toContain(
      'Adding the provider-claude-code worker',
    )
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
    await act(async () => added())
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    expect(container.textContent).toContain(INSTALLING)
  })

  it('starts it once, whatever renders or scans while it runs', async () => {
    await render([MISSING])
    await tick('Claude Code')
    await render([{ ...MISSING }])
    await tell(status('running'))
    await render([{ ...MISSING }])
    await tell(status('running'))
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    expect(fake.observers.size).toBe(1)
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
  })

  it('scans again when it is installed, and the row moves on to the sign-in', async () => {
    await render([MISSING])
    await tick('Claude Code')
    expect(reread).not.toHaveBeenCalled()
    await tell(status('succeeded', { path: '/home/me/.local/bin/claude' }))
    expect(reread).toHaveBeenCalledTimes(1)
    // By its path, which a shell may not have; also before the scan answered,
    // and when that scan failed.
    for (const [tools, path] of [
      [[MISSING], '/home/me/.local/bin/claude'],
      [[], '/home/me/.local/bin/claude'],
      [[SIGNED_OUT], '~/.local/bin/claude'],
    ] as const) {
      await render([...tools])
      expect(container.textContent).toContain(`$ ${path}  # then type /login`)
      expect(container.textContent).not.toContain(COMMAND)
      expect(container.textContent).not.toContain(INSTALLING)
    }
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
  })

  it('shows why it failed, the command to run by hand, and a way to retry', async () => {
    start = status('failed', {
      error: 'claude.ai could not be reached.',
      log: ['one', 'two', '', 'three', 'four', 'five', 'curl: (6)', ''],
    })
    await render([MISSING])
    await tick('Claude Code')
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'claude.ai could not be reached.',
    )
    // The end of what the installer printed, out of what is announced.
    const log = container.querySelector('pre')
    expect(log?.textContent).toBe('two\nthree\nfour\nfive\ncurl: (6)')
    expect(log?.closest('[role], [aria-live]')).toBeNull()
    expect(container.textContent).toContain(COMMAND)
    expect(container.textContent).toContain('$ ~/.local/bin/claude')
    expect(reread).not.toHaveBeenCalled()
    start = status('running')
    await act(async () => retry()?.click())
    expect(calls(CLAUDE_INSTALL_FN)).toBe(2)
    expect(container.textContent).toContain(INSTALLING)
    expect(container.textContent).not.toContain(COMMAND)
  })

  it('leaves the commands to the person when the worker cannot install it', async () => {
    start = Object.assign(new Error('Function not found'), {
      code: 'function_not_found',
    })
    await render([MISSING])
    await tick('Claude Code')
    expect(container.textContent).toContain(COMMAND)
    expect(container.textContent).toContain('then type /login')
    expect(container.textContent).toContain('Run these in a terminal')
    expect(container.querySelector('[role="alert"]')).toBeNull()
    expect(retry()).toBeUndefined()
  })

  it('installs nothing for a row the person never ticked, until asked', async () => {
    // A sign-in without the CLI starts checked, then Anthropic rejects it.
    const signedIn = { ...MISSING, signed_in: true }
    await render([signedIn])
    await render([signedIn], ['claude-code'])
    expect(
      container.querySelector<HTMLInputElement>(
        'input[aria-label="Connect Claude Code"]',
      )?.checked,
    ).toBe(true)
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
    expect(container.textContent).toContain(COMMAND)
    await act(async () => button('Install Claude Code')?.click())
    expect(calls(CLAUDE_INSTALL_FN)).toBe(1)
    expect(container.textContent).toContain(INSTALLING)
    expect(button('Install Claude Code')).toBeUndefined()

    // Installed, and still rejected: the scan that follows holds it, so the
    // row asks for a new sign-in and not for the same Connect again.
    await tell(status('succeeded', { path: '/home/me/.local/bin/claude' }))
    expect(reread).toHaveBeenCalledTimes(1)
    expect(refresh).not.toHaveBeenCalled()
    const installed = {
      ...signedIn,
      installed: true,
      binary_path: '~/.local/bin/claude',
    }
    await render([installed], ['claude-code'])
    expect(container.textContent).toContain('Sign-in rejected')
    expect(container.textContent).toContain(
      '$ ~/.local/bin/claude  # then type /login',
    )
  })

  it('stops following when it is unticked', async () => {
    await render([MISSING])
    await tick('Claude Code')
    expect(fake.observers.size).toBe(1)
    await tick('Claude Code')
    expect(container.textContent).not.toContain(INSTALLING)
    expect(fake.observers.size).toBe(0)
    await act(async () => {
      await vi.advanceTimersByTimeAsync(CLAUDE_INSTALL_SILENCE_MS)
    })
    expect(calls(CLAUDE_INSTALL_STATUS_FN)).toBe(0)
  })

  it('never installs for Codex, an installed Claude Code, or a scan that failed', async () => {
    await render([SIGNED_OUT, CODEX_MISSING])
    await tick('Claude Code')
    await tick('Codex')
    expect(container.textContent).toContain('npm install -g @openai/codex')
    await render([])
    expect(container.textContent).toContain(COMMAND)
    expect(calls(CLAUDE_INSTALL_FN)).toBe(0)
    expect(fake.add).not.toHaveBeenCalled()
  })
})
