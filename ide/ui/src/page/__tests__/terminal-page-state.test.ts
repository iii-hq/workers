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

const settle = () => vi.advanceTimersByTimeAsync(0)
const router = { outputFunctionId: 'iii::shell-ui::pty-output::console-test' } as TerminalOutputRouter

/** A browser: `localStorage` is every window's, `sessionStorage` one window's. */
let browser: Map<string, string>
const storage = (values: Map<string, string>) => ({
  getItem: (key: string) => values.get(key) ?? null,
  setItem: (key: string, value: string) => void values.set(key, value),
  removeItem: (key: string) => void values.delete(key),
})
/** Whose window the next lines run in. */
function inWindow(own: Map<string, string>, person: { here?: boolean; pressed?: boolean } = {}) {
  vi.stubGlobal('window', {
    localStorage: storage(browser),
    sessionStorage: storage(own),
    setInterval: (run: () => void, ms: number) => setInterval(run, ms),
    clearInterval: (id: number) => clearInterval(id),
  })
  vi.stubGlobal('document', { hasFocus: () => person.here ?? false, visibilityState: 'visible' })
  vi.stubGlobal('navigator', { userActivation: { isActive: person.pressed ?? false } })
}
let first: Map<string, string>
let second: Map<string, string>
let pages: Array<{ unmount: () => void }>
beforeEach(() => {
  vi.useFakeTimers()
  browser = new Map()
  first = new Map()
  second = new Map()
  pages = []
  inWindow(second)
})
afterEach(() => {
  for (const page of pages) page.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const terminal = (status: string, session_id = 's', conversation_id = 'chat-a') => ({
  session_id,
  cwd: '/repo',
  status,
  ui: 'shell',
  conversation_id,
  opened_at_ms: 1,
  exited: false,
})

/** The worker, with what runs right now. */
const worker = (running: object[] | Error = []) => {
  const state = { running }
  const call = vi.fn(async () => {
    if (state.running instanceof Error) throw state.running
    return { sessions: state.running }
  })
  return { state, call, host: { iii: { call } } as unknown as Host }
}

async function open({ host }: { host: Host }, options: { opened?: boolean; held?: string[] } = {}) {
  const { opened = false, held = [] } = options
  const page = mount(useTerminalPlace, { host, router, chat: 'chat-a', opened, held: () => new Set(held) })
  pages.push(page)
  await vi.advanceTimersByTimeAsync(0)
  return page
}

describe('which window shows the terminals of a chat', () => {
  it('is the one that opened them, without asking', async () => {
    const at = worker([terminal('attached')])
    expect((await open(at, { opened: true })).result.place).toBe('here')
    expect(at.call).not.toHaveBeenCalled()
  })

  it('is not one the shared layout only brought the page to', async () => {
    const at = worker([terminal('attached')])
    expect((await open(at, { held: ['s'] })).result).toMatchObject({ place: 'elsewhere', movable: true })
    // On another device: this browser has no key to it.
    expect((await open(at)).result).toMatchObject({ place: 'elsewhere', movable: false })
    expect((await open(worker(new Error('timeout')))).result.place).toBe('none')
  })

  it('brings back what nobody shows, also beside one in the IDE, and looks at no other chat', async () => {
    expect((await open(worker([terminal('detached')]))).result.place).toBe('here')
    const beside = worker([terminal('attached', 'dock'), terminal('detached')])
    expect((await open(beside, { held: ['s'] })).result.place).toBe('here')
    browser.clear()
    expect((await open(worker([terminal('detached', 's', 'chat-b')]))).result.place).toBe('none')
  })

  it("sees the other window's shell once it is there, and asks before it takes it", async () => {
    const at = worker()
    const page = await open(at, { held: ['s'] })
    expect(page.result.place).toBe('none')
    at.state.running = [terminal('attached')]
    // "New terminal", pressed before the notice has caught up.
    page.result.showHere()
    await vi.advanceTimersByTimeAsync(0)
    expect(page.result).toMatchObject({ place: 'elsewhere', movable: true })

    const waiting = await open(worker(), { held: ['s'] })
    expect(waiting.result.place).toBe('none')
  })

  it('catches up by itself, and takes nothing a reloading window lets go of', async () => {
    const at = worker()
    const page = await open(at, { held: ['s'] })
    at.state.running = [terminal('attached')]
    await vi.advanceTimersByTimeAsync(5_000)
    expect(page.result.place).toBe('elsewhere')
    at.state.running = [terminal('detached')]
    await vi.advanceTimersByTimeAsync(5_000)
    expect(page.result.place).toBe('elsewhere')
  })

  it('opens a first terminal for somebody who has just chosen the page here', async () => {
    inWindow(second, { here: true, pressed: true })
    expect((await open(worker())).result.place).toBe('here')
    browser.clear()
    // But takes none from another window.
    expect((await open(worker([terminal('attached', 'other')]))).result.place).toBe('elsewhere')
    // Pressed in the other window: this one is not in front.
    inWindow(second, { here: false, pressed: true })
    browser.clear()
    expect((await open(worker())).result.place).toBe('none')
  })

  it('stays with a window over a reload, until another one has taken it', async () => {
    const at = worker([terminal('attached')])
    inWindow(first)
    await open(at, { opened: true })
    // Reloaded: no cleanup ran.
    expect((await open(at, { held: ['s'] })).result.place).toBe('here')

    inWindow(second)
    const taking = await open(at, { held: ['s'] })
    taking.result.showHere()
    expect(taking.result.place).toBe('here')

    inWindow(first)
    expect((await open(at, { held: ['s'] })).result.place).toBe('elsewhere')
  })

  it('is forgotten when the page closes', async () => {
    const page = await open(worker(), { opened: true })
    expect([...browser.keys()].some((key) => key.includes('chat-a'))).toBe(true)
    page.unmount()
    expect(browser.size).toBe(0)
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
