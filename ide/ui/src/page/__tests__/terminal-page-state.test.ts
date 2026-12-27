import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
vi.mock('@iii-dev/console-ui', () => ({ components: {} }))
import type { TerminalOutputRouter } from '../terminal-output-router'
import { useTerminalFolder, useTerminalPlace } from '../terminal-page-state'

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
const router = { outputFunctionId: 'iii::shell-ui::pty-output::console-test' } as TerminalOutputRouter

/** One browser window: its own storage, kept over a reload. */
let storage: Map<string, string>
beforeEach(() => {
  storage = new Map()
  vi.stubGlobal('window', {
    sessionStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => void storage.set(key, value),
      removeItem: (key: string) => void storage.delete(key),
    },
  })
})
afterEach(() => vi.unstubAllGlobals())

const terminal = (status: string, chat = 'chat-a') => ({
  session_id: 's',
  cwd: '/repo',
  status,
  ui: 'shell',
  conversation_id: chat,
  opened_at_ms: 1,
  exited: false,
})

async function open(options: { sessions?: object[] | Error; opened?: boolean; chat?: string | null } = {}) {
  const { sessions = [], opened = false, chat = 'chat-a' } = options
  const call = vi.fn(async () => {
    if (sessions instanceof Error) throw sessions
    return { sessions }
  })
  const page = mount(useTerminalPlace, { host: { iii: { call } } as unknown as Host, router, chat, opened })
  const first = page.result.place
  await settle()
  return { page, call, first }
}

describe('which window shows the terminals of a chat', () => {
  it('is the one that opened them, at once and without asking', async () => {
    const { first, call } = await open({ opened: true, sessions: [terminal('attached')] })
    expect(first).toBe('here')
    expect(call).not.toHaveBeenCalled()
  })

  it('is not one the shared layout only brought the page to', async () => {
    expect((await open({ sessions: [terminal('attached')] })).page.result.place).toBe('elsewhere')
    // The other window has just pressed the button; its shell is not listed yet.
    expect((await open()).page.result.place).toBe('none')
    expect((await open({ sessions: new Error('timeout') })).page.result.place).toBe('none')
  })

  it('brings back what nobody shows, and looks at no other chat', async () => {
    expect((await open({ sessions: [terminal('detached')] })).page.result.place).toBe('here')
    storage.clear()
    expect((await open({ sessions: [terminal('detached', 'chat-b')] })).page.result.place).toBe('none')
  })

  it('stays with a window over a reload, not after its page has closed', async () => {
    const { page } = await open({ opened: true })
    // A reload runs no cleanup.
    expect((await open({ sessions: [terminal('attached')] })).first).toBe('here')
    page.unmount()
    storage.clear()
    expect((await open({ sessions: [terminal('attached')] })).page.result.place).toBe('elsewhere')
  })

  it('forgets the window when the page closes', async () => {
    const { page } = await open({ opened: true })
    expect(storage.size).toBe(1)
    page.unmount()
    expect(storage.size).toBe(0)
  })

  it('moves here when asked', async () => {
    const { page } = await open({ sessions: [terminal('attached')] })
    page.result.showHere()
    expect(page.result.place).toBe('here')
    expect(storage.size).toBe(1)
  })
})

describe('the folder of a chat', () => {
  it('keeps the last one that opened when the next cannot, and tries again', async () => {
    let gone = false
    const call = vi.fn(async (_id: string, { path }: { path: string }) => {
      if (gone) throw new Error('no such directory')
      return { path: `/real${path}` }
    })
    const host = { iii: { call } } as unknown as Host
    // The hook takes two arguments; the bare mount hands over one.
    const page = mount(({ folder }: { folder: string | null }) => useTerminalFolder(host, folder), { folder: '/a' })
    await settle()
    expect(page.result).toMatchObject({ path: '/real/a', error: null })
    gone = true
    page.rerender({ folder: '/b' })
    await settle()
    expect(page.result).toMatchObject({ path: '/real/a', error: 'no such directory' })
    gone = false
    page.result.retry()
    await settle()
    expect(page.result).toMatchObject({ path: '/real/b', error: null })
  })
})
