import { beforeEach, describe, expect, it, vi } from 'vitest'

const shared = vi.hoisted(() => ({
  components: {} as { SharedTerminal?: unknown },
  /** What the page rendered last, and how it hears that this went wrong. */
  props: null as null | {
    ref: (handle: unknown) => void
    fontSize: number
    onResize: (cols: number, rows: number) => void
    onError: (error: unknown) => void
  },
  fail: (_: unknown) => {},
  unmount: vi.fn(),
}))
vi.mock('@iii-dev/console-ui', () => ({ components: shared.components }))
vi.mock('react-dom/client', () => ({
  createRoot: (_: unknown, { onUncaughtError }: { onUncaughtError: (error: unknown) => void }) => {
    shared.fail = onUncaughtError
    return {
      // Suspense around the terminal.
      render: (element: { props: { children: { props: typeof shared.props } } }) => {
        shared.props = element.props.children.props
      },
      unmount: shared.unmount,
    }
  },
}))

import { sharedScreen, sharedTerminal } from '../screen'

const page = { activeElement: null as unknown }
const element = {
  className: '',
  tabIndex: 0,
  clientWidth: 900,
  clientHeight: 600,
  getBoundingClientRect: () => ({ width: element.clientWidth, height: element.clientHeight }),
  contains: (other: unknown) => other === element,
  focus: () => {
    page.activeElement = element
  },
  remove: vi.fn(),
}
const terminal = () => ({
  onData: vi.fn(),
  write: vi.fn(),
  reset: vi.fn(),
  focus: vi.fn(),
  dispose: vi.fn(),
})
const bytes = new Uint8Array([104, 105])

function open() {
  const onInput = vi.fn()
  const onResize = vi.fn()
  const onFailed = vi.fn()
  const container = { appendChild: vi.fn() } as unknown as HTMLElement
  const screen = sharedScreen(() => null, { container, fontSize: 14, onInput, onResize }, onFailed)
  return { screen, onInput, onResize, onFailed }
}

beforeEach(() => {
  page.activeElement = null
  Object.assign(element, { clientWidth: 900, clientHeight: 600 })
  vi.stubGlobal('window', { setTimeout: (tell: () => void, ms: number) => setTimeout(tell, ms) })
  shared.unmount.mockClear()
  element.remove.mockClear()
  vi.stubGlobal('document', { createElement: () => element, get activeElement() { return page.activeElement } })
})

it('is there only where the console has it', () => {
  expect(sharedTerminal()).toBeNull()
  shared.components.SharedTerminal = () => null
  expect(sharedTerminal()).toBe(shared.components.SharedTerminal)
})

describe('the shared terminal under tmux', () => {
  it('keeps what comes before it is there, in order', () => {
    const { screen, onInput } = open()
    screen.reset()
    screen.write(bytes)
    const handle = terminal()
    shared.props?.ref(handle)
    expect(handle.reset.mock.invocationCallOrder[0]).toBeLessThan(handle.write.mock.invocationCallOrder[0] ?? 0)
    expect(handle.write).toHaveBeenCalledExactlyOnceWith(bytes)
    expect(handle.onData).toHaveBeenCalledWith(onInput)
  })

  // Prevents: a client that attaches at a guessed size, which resizes the window
  // for everybody else in the session.
  it('says its size only once it is measured', async () => {
    const { screen, onResize } = open()
    let known = false
    const measured = screen.measured().then(() => {
      known = true
    })
    await Promise.resolve()
    expect(known).toBe(false)
    shared.props?.onResize(132, 43)
    await measured
    expect([screen.cols, screen.rows]).toEqual([132, 43])
    expect(onResize).toHaveBeenCalledWith(132, 43)
  })

  // Prevents: the window changes while the Ports tab hides the terminal, and the
  // next client opens at the size from before.
  it('says the size its pane has now, not the one it had', async () => {
    vi.useFakeTimers()
    try {
      const { screen } = open()
      let known = 0
      const ask = () =>
        void screen.measured().then(() => {
          known += 1
        })
      shared.props?.onResize(132, 43)
      ask()
      await vi.advanceTimersByTimeAsync(0)
      expect(known).toBe(1)

      element.clientWidth = 500
      ask()
      await vi.advanceTimersByTimeAsync(200)
      expect(known).toBe(1)
      shared.props?.onResize(70, 43)
      await vi.advanceTimersByTimeAsync(0)
      expect(known).toBe(2)
      expect([screen.cols, screen.rows]).toEqual([70, 43])

      // A few pixels change no grid, and nothing is said about it.
      element.clientWidth = 503
      ask()
      await vi.advanceTimersByTimeAsync(299)
      expect(known).toBe(2)
      await vi.advanceTimersByTimeAsync(1)
      expect(known).toBe(3)

      // Other letters in the same pane: another grid, which is waited for.
      screen.setFontSize(18)
      ask()
      await vi.advanceTimersByTimeAsync(200)
      expect(known).toBe(3)
      shared.props?.onResize(50, 30)
      await vi.advanceTimersByTimeAsync(0)
      expect(known).toBe(4)
      expect([screen.cols, screen.rows]).toEqual([50, 30])
      // The same size again changes nothing.
      screen.setFontSize(18)
      ask()
      await vi.advanceTimersByTimeAsync(0)
      expect(known).toBe(5)

      // Hidden again while it waits: it goes on once it is shown.
      element.clientWidth = 0
      ask()
      await vi.advanceTimersByTimeAsync(2_000)
      expect(known).toBe(5)
      element.clientWidth = 503
      await vi.advanceTimersByTimeAsync(600)
      expect(known).toBe(6)
    } finally {
      vi.useRealTimers()
    }
  })

  it('leaves it to tmux to draw when the engine does not start', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const { screen, onFailed } = open()
    shared.props?.onError(new Error('no WebAssembly'))
    expect(onFailed).toHaveBeenCalledOnce()
    screen.dispose()
    shared.props?.onError(new Error('too late'))
    expect(onFailed).toHaveBeenCalledOnce()
  })

  it('takes the keyboard late only from nobody', () => {
    const { screen } = open()
    screen.focus()
    // Somebody writes somewhere else while it loads.
    page.activeElement = 'the message box'
    const handle = terminal()
    shared.props?.ref(handle)
    expect(handle.focus).not.toHaveBeenCalled()
    screen.focus()
    expect(handle.focus).toHaveBeenCalledOnce()
  })

  it('says so when it could not be drawn, but not once it was closed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const broken = open()
    shared.fail(new Error('no engine'))
    expect(broken.onFailed).toHaveBeenCalledOnce()

    const closed = open()
    const known = vi.fn()
    void closed.screen.measured().then(known)
    const handle = terminal()
    shared.props?.ref(handle)
    closed.screen.dispose()
    closed.screen.dispose()
    shared.fail(new Error('too late'))
    expect(closed.onFailed).not.toHaveBeenCalled()
    expect(handle.dispose).toHaveBeenCalledOnce()
    expect(element.remove).toHaveBeenCalledOnce()
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(shared.unmount).toHaveBeenCalledOnce()
    // Nor is its size known now: a client that waits for it must not open.
    expect(known).not.toHaveBeenCalled()
  })
})
