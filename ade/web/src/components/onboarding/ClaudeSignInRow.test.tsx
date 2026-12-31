// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ClaudeAccountsGate } from '@/lib/backend/claude-accounts'
import type { SubscriptionChoice } from '@/lib/onboarding/plan'
import { ClaudeSignInRow, claudeSignInNote } from './ClaudeSignInRow'

const fake = vi.hoisted(() => ({
  gate: 'full' as ClaudeAccountsGate,
  claude: null as null | { global: string },
  accounts: {} as Record<
    string,
    {
      id: string
      name: string
      color: string
      email: string | null
      signedIn: boolean
      tokenExpired: boolean
    }
  >,
  addWorkers: vi.fn(),
  refreshCaps: vi.fn(),
  dialogs: [] as unknown[],
}))

vi.mock('@/lib/backend/claude-accounts', () => ({
  TMUX_WORKER: 'tmux',
  useClaudeAccounts: () => ({
    gate: fake.gate,
    capsLoaded: true,
    claude: fake.claude,
    account: (id: string | null | undefined) =>
      id ? (fake.accounts[id] ?? null) : null,
    nameOf: (id: string) => id,
  }),
}))
vi.mock('@/lib/chat-capabilities', () => ({
  refreshChatCapabilities: (...args: unknown[]) => fake.refreshCaps(...args),
}))
vi.mock('@/lib/onboarding/api', () => ({
  addWorkersWithProgress: (...args: unknown[]) => fake.addWorkers(...args),
  readableError: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
}))
vi.mock('@/components/chat/ClaudeSignInDialog', () => ({
  ClaudeSignInDialog: (props: {
    target: { id: string; name: string } | null
    onOpenChange: (open: boolean) => void
    onSignedIn?: (account: string) => void
  }) => {
    fake.dialogs.push(props.target)
    return props.target ? (
      <div data-testid="claude-dialog" data-account={props.target.id}>
        <button
          type="button"
          onClick={() => {
            props.onSignedIn?.(props.target?.id ?? '')
            props.onOpenChange(false)
          }}
        >
          finish
        </button>
        <button type="button" onClick={() => props.onOpenChange(false)}>
          close
        </button>
      </div>
    ) : null
  },
}))

const CHOICE: SubscriptionChoice = {
  kind: 'subscription',
  providerId: 'claude-code',
  worker: 'provider-claude-code',
  title: 'Claude Code',
  ready: false,
  installed: false,
  recommended: false,
  reason: 'not signed in',
  modelCount: 0,
  provider: {
    toolId: 'claude-code',
    providerId: 'claude-code',
    worker: 'provider-claude-code',
    title: 'Claude Code',
    plan: 'your Claude plan',
    install: 'npm i -g @anthropic-ai/claude-code',
    signIn: 'claude',
  },
  tool: {
    id: 'claude-code',
    name: 'Claude Code',
    installed: true,
    signed_in: false,
    provider_worker: 'provider-claude-code',
  },
  usable: false,
}

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  fake.gate = 'full'
  fake.claude = { global: 'default' }
  fake.accounts = {
    default: {
      id: 'default',
      name: 'Personal',
      color: 'violet',
      email: 'me@home.dev',
      signedIn: false,
      tokenExpired: false,
    },
  }
  fake.addWorkers.mockReset().mockResolvedValue(undefined)
  fake.refreshCaps.mockReset().mockResolvedValue(undefined)
  fake.dialogs = []
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
})

const button = (label: RegExp) => {
  const found = [...container.querySelectorAll('button')].find((entry) =>
    label.test(entry.textContent ?? ''),
  )
  if (!found) throw new Error(`no button ${label}`)
  return found
}

async function render(
  choice: SubscriptionChoice = CHOICE,
  onSignedIn = vi.fn(),
) {
  await act(async () =>
    root.render(
      <ClaudeSignInRow
        choice={choice}
        disabled={false}
        onSignedIn={onSignedIn}
      />,
    ),
  )
  return onSignedIn
}

describe('ClaudeSignInRow', () => {
  it('signs the default account in through the dialog, and says when it landed', async () => {
    const onSignedIn = await render()
    expect(container.textContent).toContain(
      'Signs in on the computer running iii',
    )
    await act(async () => button(/Sign in to Claude Code/).click())
    const dialog = container.querySelector('[data-testid="claude-dialog"]')
    expect(dialog?.getAttribute('data-account')).toBe('default')
    expect(fake.dialogs.at(-1)).toMatchObject({
      name: 'Personal',
      email: 'me@home.dev',
    })
    await act(async () => button(/^finish$/).click())
    expect(container.querySelector('[data-testid="claude-dialog"]')).toBeNull()
    expect(onSignedIn).toHaveBeenCalledTimes(1)
  })

  it('a closed dialog without a sign-in says nothing', async () => {
    const onSignedIn = await render()
    await act(async () => button(/Sign in to Claude Code/).click())
    await act(async () => button(/^close$/).click())
    expect(onSignedIn).not.toHaveBeenCalled()
  })

  it('adds tmux first where it is missing, then opens the dialog', async () => {
    fake.gate = 'install'
    fake.claude = null
    await render()
    expect(container.textContent).toContain('needs the tmux worker')
    fake.addWorkers.mockImplementation(async () => {
      fake.gate = 'full'
      fake.claude = { global: 'default' }
    })
    await act(async () => button(/Add tmux and sign in/).click())
    expect(fake.addWorkers).toHaveBeenCalledWith(['tmux'], expect.any(Function))
    expect(fake.refreshCaps).toHaveBeenCalledTimes(1)
    // The store answers: the dialog opens by itself.
    await act(async () =>
      root.render(
        <ClaudeSignInRow
          choice={CHOICE}
          disabled={false}
          onSignedIn={vi.fn()}
        />,
      ),
    )
    expect(
      container.querySelector('[data-testid="claude-dialog"]'),
    ).not.toBeNull()
  })

  it('says when the add failed', async () => {
    fake.gate = 'install'
    fake.addWorkers.mockRejectedValue(new Error('registry away'))
    await render()
    await act(async () => button(/Add tmux and sign in/).click())
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'registry away',
    )
  })

  it('points at the workers page for a tmux too old to sign in', async () => {
    fake.gate = 'update'
    await render()
    expect(container.textContent).toContain('needs a newer tmux worker')
    expect(button(/Update tmux/)).toBeDefined()
  })

  it('shows nothing without the CLI, or without the harness', async () => {
    await render({ ...CHOICE, tool: { ...CHOICE.tool!, installed: false } })
    expect(container.textContent).toBe('')
    fake.gate = 'none'
    await render()
    expect(container.textContent).toBe('')
  })

  it('has a line for every gate that shows', () => {
    expect(claudeSignInNote('full')).toMatch(/paste the code back here/)
    expect(claudeSignInNote('install')).toMatch(/tmux worker/)
    expect(claudeSignInNote('update')).toMatch(/newer tmux/)
    expect(claudeSignInNote('none')).toBeNull()
  })
})
