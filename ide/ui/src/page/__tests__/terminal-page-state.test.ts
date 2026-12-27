import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
vi.mock('@iii-dev/console-ui', () => ({ components: {} }))
import type { TerminalOutputRouter } from '../terminal-output-router'
import { useRunningFolder, useTerminalFolder, useTerminalPlace } from '../terminal-page-state'

const settle = () => vi.advanceTimersByTimeAsync(0)
const router = { outputFunctionId: 'iii::shell-ui::pty-output::console-test' } as TerminalOutputRouter

/** A browser: `localStorage` is every window's, `sessionStorage` one window's. */
let browser: Map<string, string>
const storage = (values: Map<string, string>) => ({
  getItem: (key: string) => values.get(key) ?? null,
  setItem: (key: string, value: string) => void values.set(key, value),
  removeItem: (key: string) => void values.delete(key),
})
const listeners = new Set<(event: StorageEvent) => void>()
/** A browser tells its windows what another one has written. */
function tellWindows() {
  for (const [key, newValue] of browser) for (const listener of [...listeners]) listener({ key, newValue } as StorageEvent)
}
/** Whose window the next lines run in. */
function inWindow(own: Map<string, string>, person: { here?: boolean; pressed?: boolean } = {}) {
  vi.stubGlobal('window', {
    localStorage: storage(browser),
    sessionStorage: storage(own),
    setInterval: (run: () => void, ms: number) => setInterval(run, ms),
    clearInterval: (id: number) => clearInterval(id),
    addEventListener: (_type: string, listener: (event: StorageEvent) => void) => listeners.add(listener),
    removeEventListener: (_type: string, listener: (event: StorageEvent) => void) => listeners.delete(listener),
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
  listeners.clear()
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

let events = 0
async function open({ host }: { host: Host }, options: { event?: number | null; held?: string[] } = {}) {
  const { event = null, held = [] } = options
  const page = mount(useTerminalPlace, { host, router, chat: 'chat-a', event, held: () => new Set(held) })
  pages.push(page)
  await vi.advanceTimersByTimeAsync(0)
  return page
}
const pressed = { here: true, pressed: true }

describe('which window shows the terminals of a chat', () => {
  it('is the one that was told to open them, without asking', async () => {
    const at = worker([terminal('attached')])
    expect((await open(at, { event: ++events })).result.place).toBe('here')
    expect(at.call).not.toHaveBeenCalled()
  })

  it('is not one the shared layout only brought the page to', async () => {
    const at = worker([terminal('attached')])
    expect((await open(at, { held: ['s'] })).result).toMatchObject({ place: 'waiting', movable: true })
    // On another device: this browser has no key to it.
    expect((await open(at)).result).toMatchObject({ place: 'waiting', movable: false })
    // Hidden until a moment ago, and opened again in the other window.
    expect((await open(worker([terminal('detached')]), { held: ['s'] })).result).toMatchObject({
      place: 'waiting',
      movable: true,
    })
    expect((await open(worker())).result.place).toBe('none')
  })

  it('is the one somebody has just pressed something in, if it takes nothing off a screen', async () => {
    const places: string[] = []
    for (const running of [
      [],
      [terminal('detached')],
      [terminal('attached', 'dock'), terminal('detached')],
      [terminal('attached')],
      [terminal('detached', 's', 'chat-b')],
    ]) {
      browser.clear()
      inWindow(second, pressed)
      places.push((await open(worker(running), { held: ['s'] })).result.place)
    }
    expect(places).toEqual(['here', 'here', 'here', 'waiting', 'here'])
    // Pressed a moment ago, but the person is in the other window by now.
    browser.clear()
    inWindow(second, { here: false, pressed: true })
    expect((await open(worker([terminal('detached')]))).result.place).toBe('waiting')
  })

  it('looks again before it opens a terminal on request', async () => {
    const at = worker()
    const page = await open(at, { held: ['s'] })
    expect(page.result.place).toBe('none')
    at.state.running = [terminal('attached')]
    // "New terminal", pressed before the notice has caught up.
    page.result.showHere()
    await vi.advanceTimersByTimeAsync(0)
    expect(page.result).toMatchObject({ place: 'waiting', movable: true })
    page.result.showHere()
    expect(page.result.place).toBe('here')
  })

  it('keeps the notice true, and connects to nothing by itself', async () => {
    const at = worker()
    const page = await open(at, { held: ['s'] })
    for (const running of [[terminal('attached')], [terminal('detached')], []]) {
      at.state.running = running
      await vi.advanceTimersByTimeAsync(5_000)
      expect(page.result.place).toBe(running.length > 0 ? 'waiting' : 'none')
    }
  })

  it('says that the worker is silent, and takes nothing as long as it is', async () => {
    const at = worker(new Error('timeout'))
    const page = await open(at, { held: ['s'] })
    expect(page.result.place).toBe('silent')
    page.result.showHere()
    await vi.advanceTimersByTimeAsync(0)
    expect(page.result.place).toBe('silent')
    at.state.running = [terminal('attached')]
    await vi.advanceTimersByTimeAsync(5_000)
    expect(page.result).toMatchObject({ place: 'waiting', movable: true })
  })

  it('stays with a window over a reload, until another one has taken it', async () => {
    const at = worker([terminal('attached')])
    inWindow(first)
    const showing = await open(at, { event: ++events })
    // Reloaded: no cleanup ran.
    expect((await open(at, { held: ['s'] })).result.place).toBe('here')

    inWindow(second)
    const taking = await open(at, { held: ['s'] })
    taking.result.showHere()
    expect(taking.result.place).toBe('here')

    inWindow(first)
    tellWindows()
    // It lets go at once, and offers the way back.
    expect(showing.result).toMatchObject({ place: 'waiting', movable: true })
    expect((await open(at, { held: ['s'] })).result.place).toBe('waiting')
    showing.result.showHere()
    expect(showing.result.place).toBe('here')
  })

  it('is not decided by an event that has opened the page before', async () => {
    const at = worker([terminal('attached')])
    const event = ++events
    const page = await open(at, { event })
    page.unmount()
    // A page every chat shares gets its last event again.
    expect((await open(at, { event, held: ['s'] })).result.place).toBe('waiting')
    expect((await open(at, { event: ++events, held: ['s'] })).result.place).toBe('here')
  })

  it('is forgotten when the page closes', async () => {
    const page = await open(worker(), { event: ++events })
    expect([...browser.keys()].some((key) => key.includes('chat-a'))).toBe(true)
    page.unmount()
    expect(browser.size).toBe(0)
  })
})

describe('a chat without a folder', () => {
  it('has the one its terminals run in, and is asked only without any', async () => {
    const folder = async (running: object[] | Error) => {
      const page = mount(useRunningFolder, { host: worker(running).host, router, chat: 'chat-a', needed: true })
      expect(page.result).toBeUndefined()
      await vi.advanceTimersByTimeAsync(0)
      return page.result
    }
    expect(await folder([terminal('attached')])).toBe('/repo')
    expect(await folder([terminal('attached', 's', 'chat-b')])).toBeNull()
    expect(await folder(new Error('timeout'))).toBeNull()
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
