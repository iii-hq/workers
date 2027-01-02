// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { OPEN } from '@/lib/claude-sign-in-words'

/* The worker's login_start / login_code / login_cancel, as fakes: no
   engine, no Anthropic. */
const calls = vi.hoisted(() => ({
  startLogin: vi.fn(),
  submitLoginCode: vi.fn(),
  cancelLogin: vi.fn(),
  refreshClaudeAccounts: vi.fn(),
}))
vi.mock('@/lib/backend/claude-accounts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/claude-accounts')>()),
  ...calls,
}))
const installClaude = vi.hoisted(() => vi.fn())
vi.mock('@/lib/onboarding/claude-install', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/onboarding/claude-install')>()),
  installClaude,
}))

import { ClaudeSignInDialog } from './ClaudeSignInDialog'

/** A worker's error as the browser gets it: the engine's object around it. */
const refused = (code: string, message: string) => ({
  code: 'invocation_failed',
  message: `handler error: ${JSON.stringify({ code, message })}`,
})

const NOW = Date.now()
const target = {
  id: 'personal',
  name: 'Personal',
  color: 'violet',
  email: 'me@home.dev',
  isNew: true,
}

let root: Root | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  calls.startLogin.mockResolvedValue({
    loginId: 'login_1',
    account: 'personal',
    url: 'https://claude.ai/oauth/authorize?fake=1',
    expiresAtMs: NOW + 600_000,
    email: 'me@home.dev',
  })
  calls.cancelLogin.mockResolvedValue(undefined)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  for (const fn of Object.values(calls)) fn.mockReset()
  installClaude.mockReset()
})

async function render(onMakeGlobal = vi.fn()) {
  const onOpenChange = vi.fn()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ClaudeSignInDialog
          target={target}
          onOpenChange={onOpenChange}
          globalName="Work"
          globalWeek={64}
          isGlobal={false}
          onMakeGlobal={onMakeGlobal}
        />
      </TooltipProvider>,
    ),
  )
  return { onOpenChange, onMakeGlobal }
}

const dialog = () =>
  document.body.querySelector('[role="dialog"]') as HTMLElement
const button = (text: string) =>
  [...dialog().querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === text,
  ) as HTMLButtonElement | undefined

async function submitCode(value: string) {
  const input = dialog().querySelector(
    'input[name="claude-sign-in-code"]',
  ) as HTMLInputElement
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  act(() => {
    setter?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await act(async () => button('Sign in')?.click())
}

describe('signing a Claude Code account in', () => {
  it('opens the link, takes the code, then offers to make it global', async () => {
    calls.submitLoginCode.mockResolvedValue({ email: 'me@home.dev' })
    const { onMakeGlobal } = await render()
    expect(calls.startLogin).toHaveBeenCalledWith('personal')
    expect(dialog().textContent).toContain('Sign in to Claude Code')
    expect(dialog().textContent).toContain('Personal · new account')
    // A button, not a link: a browser shows a link's address, email and all.
    expect(dialog().innerHTML).not.toContain('oauth/authorize')
    const opened = vi.spyOn(window, 'open').mockReturnValue(null)
    act(() => button(OPEN)?.click())
    expect(opened).toHaveBeenCalledWith(
      'https://claude.ai/oauth/authorize?fake=1',
      '_blank',
      'noopener,noreferrer',
    )
    await submitCode(' abc 123 ')
    expect(calls.submitLoginCode).toHaveBeenCalledWith('login_1', 'abc123')
    expect(calls.refreshClaudeAccounts).toHaveBeenCalledWith(true)
    expect(dialog().textContent).toContain('Personal is signed in')
    expect(dialog().textContent).toContain(
      'Work is the global account (64% this week)',
    )
    act(() => button('Make Personal global')?.click())
    expect(onMakeGlobal).toHaveBeenCalledWith('personal')
  })

  it('keeps the link on a code Anthropic rejected', async () => {
    calls.submitLoginCode.mockRejectedValue(
      refused('rejected', 'invalid_grant'),
    )
    await render()
    await submitCode('wrong')
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
      "Anthropic didn't accept this code. A code works once, with the link it came from: open the link again for a new one.",
    )
    expect(button('Sign in')).toBeDefined()
  })

  it('stops on an expired link and cancels a sign-in left open', async () => {
    calls.submitLoginCode.mockRejectedValue(refused('expired', 'expired'))
    await render()
    await submitCode('late')
    expect(dialog().textContent).toContain('The sign-in link expired')
    // Nothing left to cancel once the worker ended it.
    act(() => root?.unmount())
    root = null
    expect(calls.cancelLogin).not.toHaveBeenCalled()
  })

  it('cancels the login when closed while it waits', async () => {
    await render()
    act(() => root?.unmount())
    root = null
    expect(calls.cancelLogin).toHaveBeenCalledWith('login_1')
  })
})

describe('signing in on a machine without Claude Code', () => {
  const COMMAND = 'curl -fsSL https://claude.ai/install.sh | bash'
  const missing = () => refused('not_installed', 'no claude program')

  it('installs it, then starts the sign-in again', async () => {
    calls.startLogin.mockRejectedValueOnce(missing())
    let installed!: (outcome: unknown) => void
    installClaude.mockImplementation(({ onProgress }) => {
      onProgress({ line: 'Installing Claude Code', since: Date.now() })
      return new Promise((resolve) => {
        installed = resolve
      })
    })
    await render()
    expect(dialog().querySelector('[role="status"]')?.textContent).toBe(
      'Installing Claude Code',
    )
    expect(calls.startLogin).toHaveBeenCalledTimes(1)
    await act(async () =>
      installed({ kind: 'succeeded', path: null, version: null }),
    )
    expect(calls.startLogin).toHaveBeenCalledTimes(2)
    expect(installClaude).toHaveBeenCalledTimes(1)
    expect(dialog().textContent).toContain('Open the sign-in page')
  })

  it('shows why the install failed, with the command, and tries again', async () => {
    calls.startLogin.mockRejectedValueOnce(missing())
    installClaude.mockResolvedValue({
      kind: 'failed',
      error: 'The Claude Code installer failed (exit status: 6).',
      log: ['', 'curl: (6) Could not resolve host: claude.ai', ''],
    })
    await render()
    expect(dialog().textContent).toContain("Couldn't install Claude Code")
    expect(dialog().textContent).not.toContain("Claude Code isn't installed")
    expect(dialog().textContent).toContain('installer failed (exit status: 6).')
    expect(dialog().querySelector('pre')?.textContent).toBe(
      'curl: (6) Could not resolve host: claude.ai',
    )
    expect(dialog().textContent).toContain(COMMAND)
    await act(async () => button('Try again')?.click())
    expect(dialog().textContent).toContain('Open the sign-in page')
  })

  it('shows the command when the worker cannot install it', async () => {
    calls.startLogin.mockRejectedValue(missing())
    installClaude.mockResolvedValue({ kind: 'unavailable' })
    await render()
    expect(dialog().textContent).toContain("Claude Code isn't installed")
    expect(dialog().textContent).toContain('cannot install it from here')
    expect(dialog().textContent).toContain(COMMAND)
    expect(calls.startLogin).toHaveBeenCalledTimes(1)
  })

  it('installs once, even when the sign-in still finds no Claude Code', async () => {
    calls.startLogin.mockRejectedValue(missing())
    installClaude.mockResolvedValue({ kind: 'succeeded' })
    await render()
    expect(installClaude).toHaveBeenCalledTimes(1)
    expect(calls.startLogin).toHaveBeenCalledTimes(2)
    expect(dialog().textContent).toContain('no claude program')
    expect(dialog().textContent).toContain(COMMAND)
  })

  it('stops following the install when it is closed', async () => {
    calls.startLogin.mockRejectedValue(missing())
    installClaude.mockReturnValue(new Promise(() => undefined))
    await render()
    const { signal } = installClaude.mock.calls[0][0] as {
      signal: AbortSignal
    }
    expect(signal.aborted).toBe(false)
    act(() => root?.unmount())
    root = null
    expect(signal.aborted).toBe(true)
  })

  it('shows any other error as it is, and installs nothing', async () => {
    calls.startLogin.mockRejectedValue(
      refused('failed', 'Claude Code is not installed'),
    )
    await render()
    expect(dialog().textContent).toContain("Couldn't get a sign-in link")
    expect(dialog().textContent).toContain('Claude Code is not installed')
    expect(dialog().textContent).not.toContain(COMMAND)
    expect(button('Get a new link')).toBeDefined()
    expect(installClaude).not.toHaveBeenCalled()
  })
})
