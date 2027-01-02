// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  CLAUDE_INSTALL_FN,
  CLAUDE_INSTALL_STATUS_FN,
} from '@/lib/onboarding/claude-install'
import type { ToolScan } from '@/lib/onboarding/plan'

/* The engine as a fake: nothing is installed here, no worker is added. */
const fake = vi.hoisted(() => ({
  call: vi.fn<(id: string) => Promise<unknown>>(),
  scan: vi.fn<() => Promise<unknown>>(),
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
  scanMachine: fake.scan,
  installedWorkerNames: async () => new Set(['provider-claude-code']),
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
  binary_path: '/opt/claude/bin/claude',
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

const installs = () =>
  fake.call.mock.calls.filter(([id]) => id === CLAUDE_INSTALL_FN).length

let container: HTMLDivElement
let root: Root
// A fresh module each test: it keeps one scan for the whole page.
let ProviderSignIn: typeof import('./ProviderSignIn').ProviderSignIn

const render = (tools: ToolScan[] | Error, providerId = 'claude-code') => {
  fake.scan.mockImplementation(async () => {
    if (tools instanceof Error) throw tools
    return tools
  })
  return act(async () =>
    root.render(<ProviderSignIn providerId={providerId} />),
  )
}

const button = (text: string) =>
  [...container.querySelectorAll('button')].find(
    (entry) => entry.textContent === text,
  )
const click = (text: string) => act(async () => button(text)?.click())

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: NOW })
  vi.resetModules()
  ;({ ProviderSignIn } = await import('./ProviderSignIn'))
  start = status('running')
  fake.observers.clear()
  fake.scan.mockReset()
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

describe('ProviderSignIn without the Claude Code CLI', () => {
  it('offers the install and downloads nothing before the click', async () => {
    await render([MISSING])
    expect(container.textContent).toContain('the CLI was not found here')
    expect(button('Install Claude Code')).toBeDefined()
    expect(container.textContent).not.toContain(COMMAND)
    expect(installs()).toBe(0)
  })

  it('installs at the click, says so, then shows where to sign in', async () => {
    await render([MISSING])
    await click('Install Claude Code')
    expect(installs()).toBe(1)
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      INSTALLING,
    )
    expect(container.textContent).toContain('(1m 05s)')
    expect(button('Install Claude Code')).toBeUndefined()

    fake.scan.mockResolvedValue([SIGNED_OUT])
    await tell(status('succeeded', { path: '/home/me/.local/bin/claude' }))
    expect(fake.scan).toHaveBeenCalledTimes(2)
    expect(container.textContent).toContain(
      'Claude Code is installed but not signed in',
    )
    // The scan's path, once it has seen the install.
    expect(container.textContent).toContain('/opt/claude/bin/claude')
    expect(container.textContent).toContain('# then type /login')
    expect(container.textContent).not.toContain(INSTALLING)
    expect(button('Install Claude Code')).toBeUndefined()
    expect(installs()).toBe(1)
  })

  it('goes by what the install answered when the scan after it fails', async () => {
    await render([MISSING])
    start = status('succeeded', { path: '/home/my user/.local/bin/claude' })
    fake.scan.mockRejectedValue(new Error('scan timed out'))
    await click('Install Claude Code')
    expect(container.textContent).toContain(
      'Claude Code is installed but not signed in',
    )
    expect(container.textContent).toContain("'/home/my user/.local/bin/claude'")
    expect(button('Install Claude Code')).toBeUndefined()
  })

  it('scans again when it opens after an install it did not see end', async () => {
    await render([MISSING])
    await click('Install Claude Code')
    act(() => root.unmount())
    root = createRoot(container)
    await render([SIGNED_OUT])
    expect(fake.scan).toHaveBeenCalledTimes(2)
    expect(container.textContent).toContain('/opt/claude/bin/claude')
    expect(button('Install Claude Code')).toBeUndefined()
  })

  it('shows why it failed, the command by hand and Try again', async () => {
    start = status('failed', {
      error: 'Installing Claude Code needs curl or wget.',
      log: ['first', 'bash: curl: command not found'],
    })
    await render([MISSING])
    const cantWait = () => container.querySelector('[data-unmount-when-left]')
    expect(cantWait()).toBeNull()
    await click('Install Claude Code')
    // Coming back to a kept workspace must not download it again.
    expect(cantWait()).not.toBeNull()
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'Installing Claude Code needs curl or wget.',
    )
    expect(container.querySelector('pre')?.textContent).toContain(
      'bash: curl: command not found',
    )
    expect(container.textContent).toContain(COMMAND)
    expect(button('Install Claude Code')).toBeUndefined()

    start = status('running')
    await click('Try again')
    expect(installs()).toBe(2)
    expect(container.querySelector('[role="alert"]')).toBeNull()
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      INSTALLING,
    )
  })

  it('leaves the command to the person when the worker cannot install it', async () => {
    start = Object.assign(new Error('Function not found'), {
      code: 'function_not_found',
    })
    await render([MISSING])
    await click('Install Claude Code')
    expect(container.textContent).toContain(
      'This version of provider-claude-code cannot install it from here.',
    )
    expect(container.textContent).toContain(COMMAND)
    expect(container.querySelector('[role="alert"]')).toBeNull()
    expect(button('Try again')).toBeUndefined()

    // A scan that does not answer takes nothing away.
    fake.scan.mockRejectedValue(new Error('scan timed out'))
    await click('Scan again')
    expect(container.textContent).toContain(COMMAND)
    expect(button('Scan again')).toBeDefined()

    // Installed by hand: the scan sees it, and nothing is installed again.
    let answer: (tools: ToolScan[]) => void = () => undefined
    fake.scan.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    await click('Scan again')
    expect(button('Scan again')?.getAttribute('aria-busy')).toBe('true')
    await act(async () => answer([SIGNED_OUT]))
    expect(container.textContent).toContain(
      'Claude Code is installed but not signed in',
    )
    expect(container.textContent).not.toContain(COMMAND)
    expect(installs()).toBe(1)
  })

  it('shows where to sign in for a CLI that is there but signed out', async () => {
    await render([SIGNED_OUT])
    expect(container.textContent).toContain('/opt/claude/bin/claude')
    expect(container.textContent).toContain('# then type /login')
    expect(button('Install Claude Code')).toBeUndefined()
  })

  it.each([
    ['a scan that did not answer', new Error('scan timed out'), 'claude-code'],
    [
      'a sign-in that is there',
      [{ ...MISSING, signed_in: true }],
      'claude-code',
    ],
    ['Codex', [{ ...MISSING, id: 'codex', name: 'Codex' }], 'openai-codex'],
  ] as const)('offers no install for %s', async (_, tools, providerId) => {
    await render(tools instanceof Error ? tools : [...tools], providerId)
    expect(container.querySelector('section')).not.toBeNull()
    expect(container.querySelector('button')).toBeNull()
    expect(container.textContent).not.toContain(COMMAND)
  })
})
