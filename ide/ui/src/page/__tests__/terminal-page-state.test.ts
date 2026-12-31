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
let used: Set<number>
const visible = new Set<() => void>()
const listeners = new Set<(event: StorageEvent) => void>()
/** A browser tells its windows what another one has written. */
function tellWindows() {
  for (const [key, newValue] of browser) for (const listener of [...listeners]) listener({ key, newValue } as StorageEvent)
}
/** Whose window the next lines run in. */
function inWindow(own: Map<string, string>, person: { here?: boolean; pressed?: boolean } = {}) {
  vi.stubGlobal('window', {
    __iiiTerminalEvents: used,
    localStorage: storage(browser),
    sessionStorage: storage(own),
    setInterval: (run: () => void, ms: number) => setInterval(run, ms),
    clearInterval: (id: number) => clearInterval(id),
    addEventListener: (_type: string, listener: (event: StorageEvent) => void) => listeners.add(listener),
    removeEventListener: (_type: string, listener: (event: StorageEvent) => void) => listeners.delete(listener),
  })
  vi.stubGlobal('document', {
    hasFocus: () => person.here ?? false,
    visibilityState: 'visible',
    addEventListener: (_type: string, listener: () => void) => visible.add(listener),
    removeEventListener: (_type: string, listener: () => void) => visible.delete(listener),
  })
  vi.stubGlobal('navigator', { userActivation: { isActive: person.pressed ?? false } })
}
let first: Map<string, string>
let second: Map<string, string>
let pages: Array<{ unmount: () => void }>
beforeEach(() => {
  vi.useFakeTimers()
  browser = new Map()
  used = new Set()
  startOver.mockClear()
  first = new Map()
  second = new Map()
  pages = []
  inWindow(second)
})
afterEach(() => {
  for (const page of pages) page.unmount()
  listeners.clear()
  visible.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** A terminal on the screen of `tab`, or (without one) on none. */
const terminal = (tab: string | null, session_id = 's', conversation_id = 'chat-a') => ({
  session_id,
  cwd: '/repo',
  status: tab === null ? 'detached' : 'attached',
  output_function_id: tab === null ? null : `iii::shell-ui::pty-output::${tab}`,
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
const startOver = vi.fn()
/** The page in one window (`tab`: where that window gets its output). */
async function open(
  { host }: { host: Host },
  options: { tab?: string; event?: number | null; held?: string[] } = {},
) {
  const { tab = 'second', event = null, held = ['s'] } = options
  const page = mount(useTerminalPlace, {
    host,
    router: { outputFunctionId: `iii::shell-ui::pty-output::${tab}` } as TerminalOutputRouter,
    chat: 'chat-a',
    event,
    held: () => new Set(held),
    startOver,
  })
  pages.push(page)
  await settle()
  return page
}
/** The first window has opened the chat's terminal with the button. */
async function firstShows(at: ReturnType<typeof worker>) {
  inWindow(first)
  const page = await open(at, { tab: 'first', event: ++events })
  at.state.running = [terminal('first')]
  inWindow(second)
  return page
}
const pressed = { here: true, pressed: true }

describe('which window shows the terminals of a chat', () => {
  it('is the one that was told to open them, and no other that has the page', async () => {
    const at = worker()
    expect((await firstShows(at)).result.place).toBe('here')
    expect((await open(at)).result).toMatchObject({ place: 'waiting', movable: true })
    // Hidden until a moment ago, and opened again in the first window.
    at.state.running = [terminal(null)]
    expect((await open(at)).result).toMatchObject({ place: 'waiting', movable: true })
    at.state.running = []
    expect((await open(at)).result.place).toBe('none')
  })

  it('is one somebody has just pressed something in, if it takes nothing off a screen', async () => {
    const places: string[] = []
    for (const running of [
      [],
      [terminal(null)],
      [terminal('second', 'dock'), terminal(null)],
      [terminal('first')],
      [terminal(null, 's', 'chat-b')],
    ]) {
      browser.clear()
      inWindow(second, pressed)
      places.push((await open(worker(running))).result.place)
    }
    expect(places).toEqual(['here', 'here', 'here', 'waiting', 'here'])
    // Pressed a moment ago, but the person is in the other window by now.
    browser.clear()
    inWindow(second, { here: false, pressed: true })
    expect((await open(worker([terminal(null)]))).result.place).toBe('waiting')
  })

  it('offers no terminal that has gone to another device or to the dock since', async () => {
    // The lease is still in the storage; the button was pressed.
    for (const tab of ['phone', 'second']) {
      const page = await open(worker([terminal(tab)]), { event: ++events })
      expect(page.result, tab).toMatchObject({ place: 'waiting', movable: false })
    }
    const at = worker()
    await firstShows(at)
    at.state.running = [terminal('phone')]
    expect((await open(at)).result.movable).toBe(false)
  })

  it('starts another one beside those, and forgets the old leases only then', async () => {
    const at = worker([terminal('phone')])
    const page = await open(at)
    page.result.showHere()
    expect(startOver).not.toHaveBeenCalled()
    await settle()
    expect(startOver).toHaveBeenCalledOnce()
    expect(page.result.place).toBe('here')
  })

  it('does not trust an old notice', async () => {
    const at = worker([terminal('phone')])
    const page = await open(at)
    // Meanwhile the phone's has ended, and the first window has opened its own.
    at.state.running = []
    await firstShows(at)
    page.result.showHere()
    await settle()
    expect(startOver).not.toHaveBeenCalled()
    expect(page.result).toMatchObject({ place: 'waiting', movable: true })
  })

  it('keeps the notice true, and connects to nothing by itself', async () => {
    const at = worker()
    const page = await open(at)
    for (const running of [[terminal('phone')], [terminal(null)], []]) {
      at.state.running = running
      await vi.advanceTimersByTimeAsync(5_000)
      expect(page.result.place).toBe(running.length > 0 ? 'waiting' : 'none')
    }
    // At once when somebody comes back to the window.
    at.state.running = [terminal('phone')]
    for (const seen of [...visible]) seen()
    await settle()
    expect(page.result.place).toBe('waiting')
  })

  it('offers to move a terminal as soon as the other window can hand it over', async () => {
    const at = worker()
    const held: string[] = []
    // The shared layout brings the page into both windows at once: here it looks
    // before the first window has the key to its shell.
    await firstShows(at)
    const page = await open(at, { held })
    expect(page.result).toMatchObject({ place: 'waiting', movable: false })
    held.push('s')
    browser.set('iii::shell-ui::terminal-leases::chat::chat-a', '[]')
    tellWindows()
    await settle()
    expect(page.result).toMatchObject({ place: 'waiting', movable: true })
    // Its key is renewed all the time; nothing is left to find out.
    const looks = at.call.mock.calls.length
    tellWindows()
    await settle()
    expect(at.call.mock.calls.length).toBe(looks)
  })

  it('says that the worker is silent, and takes nothing as long as it is', async () => {
    const at = worker()
    await firstShows(at)
    const running = at.state.running
    at.state.running = new Error('timeout')
    const page = await open(at)
    expect(page.result.place).toBe('silent')
    page.result.showHere()
    await settle()
    expect(page.result.place).toBe('silent')
    at.state.running = running
    await vi.advanceTimersByTimeAsync(5_000)
    expect(page.result).toMatchObject({ place: 'waiting', movable: true })
  })

  it('stays with a window over a reload, until another one has taken it', async () => {
    const at = worker()
    const showing = await firstShows(at)
    inWindow(first)
    // Reloaded: no cleanup ran, and the output goes to a new address.
    expect((await open(at, { tab: 'first-again' })).result.place).toBe('here')
    at.state.running = [terminal('first-again')]

    inWindow(second)
    const taking = await open(at)
    taking.result.showHere()
    await settle()
    expect(taking.result.place).toBe('here')
    at.state.running = [terminal('second')]

    inWindow(first)
    tellWindows()
    // It lets go at once, and offers the way back.
    expect(showing.result).toMatchObject({ place: 'waiting', movable: true })
    expect((await open(at, { tab: 'first' })).result.place).toBe('waiting')
    showing.result.showHere()
    await settle()
    expect(showing.result.place).toBe('here')
  })

  it('is not one that comes back after somebody else has shown them', async () => {
    const at = worker()
    await firstShows(at)
    // Its tab was closed: no cleanup ran, and nobody had them on screen. Then
    // the phone did, and the tab is opened again.
    at.state.running = [terminal('phone')]
    inWindow(first)
    const back = await open(at, { tab: 'first-again' })
    expect(back.result).toMatchObject({ place: 'waiting', movable: false })
    at.state.running = [terminal(null)]
    expect((await open(at, { tab: 'first-again' })).result.place).toBe('here')
  })

  it('goes on after a reload once a silent worker answers', async () => {
    const at = worker()
    await firstShows(at)
    at.state.running = new Error('timeout')
    inWindow(first)
    const back = await open(at, { tab: 'first-again' })
    expect(back.result.place).toBe('silent')
    at.state.running = [terminal('first')]
    await vi.advanceTimersByTimeAsync(5_000)
    expect(back.result.place).toBe('here')
  })

  it('is not decided by an event that has opened the page before', async () => {
    const at = worker()
    const event = ++events
    inWindow(first)
    const page = await open(at, { tab: 'first', event })
    page.unmount()
    at.state.running = [terminal(null)]
    // A page every chat shares gets its last event again, and a worker update
    // loads this code anew.
    vi.resetModules()
    const { useTerminalPlace: fresh } = await import('../terminal-page-state')
    const props = { host: at.host, router, chat: 'chat-a', event, held: () => new Set<string>(), startOver }
    const again = mount(fresh, props)
    pages.push(again)
    await settle()
    expect(again.result.place).toBe('waiting')
    expect((await open(at, { event: ++events })).result.place).toBe('here')
  })

  it('is forgotten when the page closes', async () => {
    const page = await open(worker(), { event: ++events })
    expect([...browser.keys()].some((key) => key.includes('chat-a'))).toBe(true)
    page.unmount()
    expect(browser.size).toBe(0)
  })
})

describe('a chat without a folder', () => {
  it('has the one its terminals run in, also when the worker answers late', async () => {
    const at = worker(new Error('timeout'))
    const page = await open(at)
    expect(page.result).toMatchObject({ place: 'silent', folder: undefined })
    at.state.running = [terminal('phone')]
    await vi.advanceTimersByTimeAsync(5_000)
    expect(page.result.folder).toBe('/repo')
    // Another chat's say nothing about this one.
    expect((await open(worker([terminal('phone', 's', 'chat-b')]))).result.folder).toBeNull()
  })

  it('has it after a reload too', async () => {
    const at = worker()
    await firstShows(at)
    inWindow(first)
    expect((await open(at, { tab: 'first-again' })).result).toMatchObject({ place: 'here', folder: '/repo' })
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
