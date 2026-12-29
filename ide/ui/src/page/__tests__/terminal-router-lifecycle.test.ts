import { describe, expect, it, vi } from 'vitest'
import setup, { type PageServices } from '../../../page'
import { watchGit } from '../git-watch'
import type { TerminalOutputRouter } from '../terminal-output-router'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  useLayoutEffect: (effect: () => void) => effect(),
  useSyncExternalStore: (_subscribe: unknown, read: () => unknown) => read(),
}))

vi.mock('../../function-call', () => ({
  createShellCallRenderer: () => ({}),
}))
vi.mock('../../function-call/AgentRunView', () => ({
  createAgentRunRenderer: () => ({}),
}))
vi.mock('../../function-call/FileChangesView', () => ({
  createFileChangesRenderer: () => ({}),
}))
vi.mock('../../function-call/ScaffoldView', () => ({
  createScaffoldRenderer: () => ({}),
}))
vi.mock('../ShellTurnSummary', () => ({ ShellTurnSummary: () => null }))
vi.mock('../BranchPicker', () => ({ createBranchPicker: () => () => null }))

describe('terminal output router lifecycle', () => {
  it('owns one router for the loaded UI asset and disposes it on teardown', async () => {
    const offOutput = vi.fn()
    const pageRegister = vi.fn((_registration: unknown) => vi.fn())
    const registerComposerControl = vi.fn((_control: unknown) => vi.fn())
    const Body = () => null
    const importModule = vi.fn(async () => ({ default: Body }))
    const host = {
      components: { PageShell: 'main', PageHeader: 'header' },
      importModule,
      iii: {
        browserId: 'console-test',
        on: vi.fn(() => offOutput),
      },
      pages: { register: pageRegister },
      functionCalls: { register: vi.fn(() => vi.fn()) },
      chat: { registerTurnSummary: vi.fn(() => vi.fn()), registerComposerControl },
    } as never

    const teardown = setup(host)
    type Props = { terminalRouter: TerminalOutputRouter; services: PageServices }
    const registration = pageRegister.mock.calls[0]?.[0] as {
      render: (props: object) => { props: Props; type: (props: Props) => { type: unknown; props: Props } }
    }
    const page = registration.render({})
    const { terminalRouter, services } = page.props
    expect(importModule).not.toHaveBeenCalled()
    page.type(page.props)
    expect(importModule).toHaveBeenCalledWith('ide/page-body.js')
    await Promise.resolve()
    const other = registration.render({})
    const loaded = other.type(other.props)
    expect(loaded.type).toBe(Body)
    expect(loaded.props.services).toBe(services)
    expect(services.watchGit).toBe(watchGit)
    expect(loaded.props.terminalRouter).toBe(terminalRouter)
    expect(importModule).toHaveBeenCalledOnce()

    // The body has its own copy of the router module.
    vi.resetModules()
    const { terminalOutputRouterHost } = await import('../terminal-output-router')
    expect(terminalOutputRouterHost(terminalRouter)).toBe(host)
    expect(offOutput).not.toHaveBeenCalled()
    // The worktree switcher sits in the composer's project strip.
    expect(registerComposerControl).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'ide-worktree-switcher', placement: 'project' }),
    )

    teardown()

    expect(offOutput).toHaveBeenCalledOnce()
    expect(() => terminalOutputRouterHost(terminalRouter)).toThrow('terminal output router is disposed')
  })
})
