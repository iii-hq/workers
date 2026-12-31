// @vitest-environment jsdom
/**
 * Which terminal draws the agent's output, and what the session gets from it.
 * The console's shared terminal and xterm are stand-ins.
 */
import type { SharedTerminalHandle, SharedTerminalProps } from '@iii-dev/console-ui'
import { act, useImperativeHandle } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const parts = vi.hoisted(() => ({
  components: {} as Record<string, unknown>,
  xterms: [] as { size: number; written: Uint8Array[]; type: (data: string) => void; disposed: boolean }[],
}))
vi.mock('@iii-dev/console-ui', () => ({ components: parts.components }))
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit() {}
  },
}))
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80
    rows = 24
    options: { fontSize: number }
    log: (typeof parts.xterms)[number]
    constructor(options: { fontSize: number }) {
      this.options = options
      this.log = { size: options.fontSize, written: [], type: () => undefined, disposed: false }
      parts.xterms.push(this.log)
    }
    loadAddon() {}
    open() {}
    onData(listener: (data: string) => void) {
      this.log.type = listener
    }
    onResize() {}
    write(bytes: Uint8Array) {
      this.log.written.push(bytes)
    }
    reset() {}
    focus() {}
    dispose() {
      this.log.disposed = true
    }
  },
}))

const { createScreen } = await import('./screen')

const shared = {
  props: null as SharedTerminalProps | null,
  calls: [] as string[],
  type: (_: Uint8Array) => {},
  atBottom: true,
}
function Shared(props: SharedTerminalProps) {
  shared.props = props
  useImperativeHandle(
    props.ref,
    () =>
      ({
        write: (data: Uint8Array) => {
          shared.calls.push(`write ${new TextDecoder().decode(data)}`)
          shared.atBottom = false
        },
        reset: () => shared.calls.push('reset'),
        focus: () => shared.calls.push('focus'),
        dispose: () => shared.calls.push('dispose'),
        isAtBottom: () => shared.atBottom,
        scrollToBottom: () => {
          shared.calls.push('bottom')
          shared.atBottom = true
        },
        onData: (listener: (data: Uint8Array) => void) => {
          shared.type = listener
          return () => undefined
        },
      }) as unknown as SharedTerminalHandle,
    [],
  )
  return null
}

const bytes = (text: string) => new TextEncoder().encode(text)

function setup({ own = false, width = 800 } = {}) {
  const container = document.createElement('div')
  Object.defineProperties(container, { clientWidth: { value: width }, clientHeight: { value: 400 } })
  const input: string[] = []
  const sizes: string[] = []
  const onSharedFailed = vi.fn()
  const screen = createScreen({
    container,
    fontSize: 14,
    own,
    onInput: (data) => input.push(new TextDecoder().decode(data)),
    onResize: (cols, rows) => sizes.push(`${cols}x${rows}`),
    onSharedFailed,
  })
  return { container, input, sizes, onSharedFailed, screen }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  parts.components.SharedTerminal = Shared
  parts.xterms.length = 0
  Object.assign(shared, { props: null, calls: [], atBottom: true })
})
afterEach(() => {
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe("on the console's shared terminal", () => {
  it('keeps what comes before the terminal is there, in order', async () => {
    const { screen, container } = setup()
    screen.reset()
    screen.write(bytes('hello'))
    document.body.append(container)
    screen.focus()
    expect(shared.calls).toEqual([])
    await act(async () => {})
    expect(shared.calls).toEqual(['reset', 'write hello', 'bottom', 'focus'])
    expect(parts.xterms).toEqual([])
  })

  it('leaves the keyboard to somebody who writes elsewhere by the time it is there', async () => {
    const { screen, container } = setup()
    const box = document.createElement('textarea')
    document.body.append(container, box)
    box.focus()
    screen.focus()
    expect(container.contains(document.activeElement)).toBe(true)
    box.focus()
    await act(async () => {})
    expect(shared.calls).toEqual([])
    expect(document.activeElement).toBe(box)
  })

  it('stays where the reader has scrolled to', async () => {
    const { screen } = setup()
    await act(async () => {})
    shared.atBottom = false
    screen.write(bytes('more'))
    expect(shared.calls).toEqual(['write more'])
  })

  it('hands on what is typed, byte for byte', async () => {
    const { input } = setup()
    await act(async () => {})
    shared.type(bytes('ä\r'))
    expect(input).toEqual(['ä\r'])
  })

  it("waits for the pane's grid before a session starts", async () => {
    const { screen, sizes } = setup()
    await act(async () => {})
    let ready = false
    const measured = screen.measured().then(() => {
      ready = true
    })
    await new Promise((resolve) => setTimeout(resolve, 40))
    expect(ready).toBe(false)
    shared.props?.onResize?.(120, 40)
    await measured
    expect([screen.cols, screen.rows]).toEqual([120, 40])
    expect(sizes).toEqual(['120x40'])
  })

  it('does not wait for ever', async () => {
    const { screen } = setup()
    await act(async () => {})
    vi.useFakeTimers()
    const late = screen.measured()
    await vi.advanceTimersByTimeAsync(5_100)
    await late
    expect([screen.cols, screen.rows]).toEqual([80, 24])
  })

  it('does not wait in a pane that shows nothing', async () => {
    const { screen } = setup({ width: 0 })
    await act(async () => {})
    const before = performance.now()
    await screen.measured()
    expect(performance.now() - before).toBeLessThan(1_000)
  })

  it('follows the font size', async () => {
    const { screen } = setup()
    await act(async () => {})
    await act(async () => screen.setFontSize(20))
    expect(shared.props?.fontSize).toBe(20)
  })

  it('ends with the session, and hears nothing after that', async () => {
    const { screen, container, sizes } = setup()
    await act(async () => {})
    await act(async () => {
      screen.dispose()
      screen.write(bytes('late'))
      shared.props?.onResize?.(10, 10)
    })
    expect(shared.calls).toEqual(['dispose'])
    expect(sizes).toEqual([])
    expect(container.childElementCount).toBe(0)
  })

  it('says so when it cannot be drawn', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    parts.components.SharedTerminal = () => {
      throw new Error('no engine')
    }
    // `act` would throw the error itself instead of reporting it.
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
    const { onSharedFailed, screen } = setup()
    // Nobody waits for the size of a terminal that never comes.
    await screen.measured()
    await vi.waitFor(() => expect(onSharedFailed).toHaveBeenCalledTimes(1))
  })
})

describe("on this package's own xterm", () => {
  it.each([
    ['an older console', () => delete parts.components.SharedTerminal, false],
    ['a shared terminal that failed', () => true, true],
  ])('draws on %s', (_name, prepare, own) => {
    prepare()
    const { screen, input } = setup({ own })
    expect(shared.props).toBeNull()
    expect(parts.xterms).toHaveLength(1)
    screen.write(bytes('hello'))
    parts.xterms[0].type('ä')
    expect(parts.xterms[0].written).toEqual([bytes('hello')])
    expect(input).toEqual(['ä'])
    screen.dispose()
    expect(parts.xterms[0].disposed).toBe(true)
  })
})
