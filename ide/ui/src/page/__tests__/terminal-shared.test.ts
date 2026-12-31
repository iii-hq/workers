import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const font = vi.hoisted(() => ({ size: 13 }))
vi.mock('@iii-workers/terminal-font', () => ({
  useTerminalFontSize: () => [font.size, () => undefined],
}))

/* This console publishes the shared terminal, so the pane draws with it and
   never loads its own xterm. The fake component records its props (the ref the
   view sets, onResize, fontSize). */
const shared = vi.hoisted(() => ({
  props: null as Record<string, unknown> | null,
}))
function FakeSharedTerminal(props: Record<string, unknown>) {
  shared.props = props
  return null
}
vi.mock('@iii-dev/console-ui', () => ({
  components: { SharedTerminal: FakeSharedTerminal },
}))

/* The view mounts the component in its own React root; capture what it renders
   so the test can reach the ref the component is given. */
const roots = vi.hoisted(() => ({
  rendered: [] as unknown[],
  unmounts: 0,
  fail: null as ((error: unknown) => void) | null,
}))
vi.mock('react-dom/client', () => ({
  createRoot: (
    _element: unknown,
    options: { onUncaughtError: (error: unknown) => void },
  ) => {
    roots.fail = options.onUncaughtError
    return {
      render: (element: unknown) => roots.rendered.push(element),
      unmount: () => {
        roots.unmounts += 1
      },
    }
  },
}))

interface SharedHandle {
  write: ReturnType<typeof vi.fn>
  resize: ReturnType<typeof vi.fn>
  focus: ReturnType<typeof vi.fn>
  reset: ReturnType<typeof vi.fn>
  scrollToBottom: ReturnType<typeof vi.fn>
  isAtBottom: ReturnType<typeof vi.fn>
  dispose: ReturnType<typeof vi.fn>
  onData: ReturnType<typeof vi.fn>
  onScroll: ReturnType<typeof vi.fn>
  getSelection: ReturnType<typeof vi.fn>
  onSelectionChange: ReturnType<typeof vi.fn>
}
function fakeHandle(atBottom: boolean): SharedHandle {
  return {
    write: vi.fn(),
    resize: vi.fn(),
    focus: vi.fn(),
    reset: vi.fn(),
    scrollToBottom: vi.fn(),
    isAtBottom: vi.fn(() => atBottom),
    dispose: vi.fn(),
    onData: vi.fn(() => () => undefined),
    onScroll: vi.fn(() => () => undefined),
    getSelection: vi.fn(() => ''),
    onSelectionChange: vi.fn(() => () => undefined),
  }
}

/** The ref the view handed the shared component, from the rendered tree. */
function capturedRef(): (handle: SharedHandle | null) => void {
  const element = roots.rendered.at(-1) as {
    props: { children: { props: { ref: (handle: SharedHandle | null) => void } } }
  }
  return element.props.children.props.ref
}

let mount: typeof import('./bare-hooks').mount
let useTerminalSession: typeof import('../terminal-session').useTerminalSession
let createTerminalOutputRouter: typeof import('../terminal-output-router').createTerminalOutputRouter
let createTerminalConnectionCoordinator: typeof import('../terminal-session-state').createTerminalConnectionCoordinator

const paneSize = { width: 800, height: 400 }
const container = {
  appendChild: () => undefined,
  getBoundingClientRect: () => paneSize,
} as never

beforeEach(async () => {
  vi.resetModules()
  shared.props = null
  roots.rendered = []
  roots.unmounts = 0
  roots.fail = null
  font.size = 13
  paneSize.width = 800
  vi.doMock('react', async (original) => {
    const { hooks } = await import('./bare-hooks')
    return {
      ...(await original<typeof import('react')>()),
      ...hooks,
      useReducer<S, A>(reduce: (last: S, action: A) => S, arg: unknown, init: (arg: unknown) => S) {
        const [state, set] = hooks.useState(() => init(arg)) as [S, (next: (last: S) => S) => void]
        return [state, (action: A) => set((last: S) => reduce(last, action))]
      },
    }
  })
  ;({ mount } = await import('./bare-hooks'))
  ;({ useTerminalSession } = await import('../terminal-session'))
  ;({ createTerminalOutputRouter } = await import('../terminal-output-router'))
  ;({ createTerminalConnectionCoordinator } = await import('../terminal-session-state'))
  vi.useFakeTimers()
  vi.stubGlobal('window', {
    atob,
    btoa,
    setTimeout: (run: () => void, ms: number) => setTimeout(run, ms),
    clearTimeout: (id: number) => clearTimeout(id),
    setInterval: () => 0,
    clearInterval: () => undefined,
    requestAnimationFrame: (run: () => void) => {
      run()
      return 1
    },
    cancelAnimationFrame: () => undefined,
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
  })
  vi.stubGlobal('document', {
    activeElement: null,
    body: {},
    documentElement: {},
    createElement: () => ({
      className: '',
      appendChild: () => undefined,
      remove: () => undefined,
    }),
  })
  class Observer {
    observe() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', Observer)
  vi.stubGlobal('MutationObserver', Observer)
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function mountPane() {
  const importModule = vi.fn(async () => {
    throw new Error('the shared terminal should load no xterm module')
  })
  const host = {
    iii: {
      browserId: 'console-test',
      on: () => () => undefined,
      addConnectionStateListener: () => () => undefined,
      call: async () => undefined,
    },
    importModule,
  } as unknown as Host
  const coordinator = createTerminalConnectionCoordinator(() => 'request-1')
  coordinator.closing = true
  const props = {
    paneId: 'pane-1',
    root: '/repo',
    visible: true,
    router: createTerminalOutputRouter(host),
    leaseStore: null,
    storageKey: 'shared',
    connectionCoordinator: coordinator,
  }
  const pane = mount(useTerminalSession, props)
  pane.result.setContainer(container)
  return { pane, props, importModule }
}

/** Lets the calls to the worker and what follows them settle. */
async function settle() {
  for (let turn = 0; turn < 10; turn += 1) await vi.advanceTimersByTimeAsync(0)
}

/** A pane whose shell runs: `emit` is output the worker sends. */
async function mountShell() {
  const calls: string[] = []
  let output: (event: unknown) => void = () => undefined
  const connection = {
    session_id: 'session-1',
    access_key: 'access-1',
    reconnect_token: 'reconnect-1',
    cwd: '/repo',
  }
  const host = {
    iii: {
      browserId: 'console-test',
      on: (_id: string, handler: (event: unknown) => void) => {
        output = handler
        return () => undefined
      },
      addConnectionStateListener: () => () => undefined,
      call: async (id: string) => {
        calls.push(id)
        if (id !== 'shell::pty::attach') return connection
        const frames = [{ sequence: 1, data: btoa('replayed') }]
        return { ...connection, status: 'attached', frames, truncated: false, next_sequence: 2 }
      },
    },
    // The pane's own xterm, still loading.
    importModule: () => new Promise(() => undefined),
  } as unknown as Host
  const pane = mount(useTerminalSession, {
    paneId: 'pane-1',
    root: '/repo',
    visible: true,
    router: createTerminalOutputRouter(host),
    leaseStore: null,
    storageKey: 'shared-shell',
    connectionCoordinator: createTerminalConnectionCoordinator(() => 'request-1'),
  })
  pane.result.setContainer(container)
  await settle()
  const emit = (sequence: number, text: string) =>
    output({
      session_id: 'session-1',
      sequence,
      data: btoa(text),
      eof: false,
      exit_code: null,
      signal: null,
      error: null,
    })
  return { pane, calls, emit }
}

const written = (handle: SharedHandle) =>
  handle.write.mock.calls.map(([data]) => new TextDecoder().decode(data as Uint8Array))

describe('a console that publishes the shared terminal', () => {
  it('draws with it and loads no xterm', () => {
    const { importModule } = mountPane()
    expect(importModule).not.toHaveBeenCalled()
    expect(roots.rendered).toHaveLength(1)
    // The shared component is given the pane's font and a resize sink.
    const element = roots.rendered[0] as {
      props: { children: { props: Record<string, unknown> } }
    }
    const props = element.props.children.props
    expect(props.fontSize).toBe(13)
    expect(typeof props.onResize).toBe('function')
    expect(typeof props.ref).toBe('function')
  })

  it('draws what the shell sent before it was ready, and follows from the bottom only', async () => {
    const { emit } = await mountShell()
    const handle = fakeHandle(true)
    emit(1, 'early')
    capturedRef()(handle)
    expect(written(handle)).toEqual(['early'])
    expect(handle.scrollToBottom).not.toHaveBeenCalled()

    // The output left the viewport behind.
    handle.isAtBottom.mockReturnValueOnce(true).mockReturnValueOnce(false)
    emit(2, 'more')
    expect(handle.scrollToBottom).toHaveBeenCalledOnce()

    // The user has scrolled up: it stays there.
    handle.isAtBottom.mockReturnValue(false)
    emit(3, 'and more')
    expect(handle.scrollToBottom).toHaveBeenCalledOnce()
    expect(written(handle)).toEqual(['early', 'more', 'and more'])
  })

  it('tells the shell its size, but not that of a sliver', async () => {
    const { calls } = await mountShell()
    const element = roots.rendered[0] as {
      props: { children: { props: { onResize: (cols: number, rows: number) => void } } }
    }
    const { onResize } = element.props.children.props
    paneSize.width = 12
    onResize(2, 20)
    await vi.advanceTimersByTimeAsync(100)
    expect(calls).not.toContain('shell::pty::resize')
    paneSize.width = 800
    onResize(90, 20)
    await vi.advanceTimersByTimeAsync(100)
    expect(calls).toContain('shell::pty::resize')
  })

  it('reports scrolling up through the pane state', () => {
    const { pane } = mountPane()
    const handle = fakeHandle(true)
    capturedRef()(handle)
    const onScroll = handle.onScroll.mock.calls[0][0] as () => void
    handle.isAtBottom.mockReturnValue(false)
    onScroll()
    expect(pane.result.atBottom).toBe(false)
  })

  it('searches where the terminal can', async () => {
    const { pane } = mountPane()
    expect(pane.result.canFind()).toBe(false)
    const find = vi.fn(() => ({ index: 0, total: 2 }))
    const endFind = vi.fn()
    capturedRef()(Object.assign(fakeHandle(true), { find, endFind, canFind: () => true }))
    expect(pane.result.canFind()).toBe(true)
    expect(pane.result.find('error', 'newest')).toEqual({ index: 0, total: 2 })
    expect(find).toHaveBeenCalledWith('error', 'newest')
    pane.result.endFind()
    expect(endFind).toHaveBeenCalledOnce()
  })

  it('offers no search on a console from before it', () => {
    const { pane } = mountPane()
    capturedRef()(fakeHandle(true))
    expect(pane.result.canFind()).toBe(false)
    expect(pane.result.find('error', 'newest')).toBeNull()
    expect(() => pane.result.endFind()).not.toThrow()
  })

  it('changes the type without mounting another terminal', () => {
    const { pane, props } = mountPane()
    capturedRef()(fakeHandle(true))
    font.size = 16
    pane.rerender(props)
    const element = roots.rendered.at(-1) as {
      props: { children: { props: { fontSize: number } } }
    }
    expect(element.props.children.props.fontSize).toBe(16)
    expect(roots.unmounts).toBe(0)
  })

  it('has the shell replayed when the shared terminal breaks with output on it', async () => {
    const { calls, emit } = await mountShell()
    capturedRef()(fakeHandle(true))
    emit(1, 'on screen')
    expect(calls).not.toContain('shell::pty::attach')
    roots.fail?.(new Error('unreachable'))
    await settle()
    expect(calls).toContain('shell::pty::attach')
  })

  it('draws with its own xterm once the shared terminal cannot be drawn', async () => {
    const { importModule } = mountPane()
    const handle = fakeHandle(true)
    capturedRef()(handle)
    expect(importModule).not.toHaveBeenCalled()

    roots.fail?.(new Error('Failed to fetch dynamically imported module'))
    expect(importModule).toHaveBeenCalledExactlyOnceWith('ide/xterm.js')
    expect(handle.dispose).toHaveBeenCalledOnce()
    await Promise.resolve()
    expect(roots.unmounts).toBe(1)
  })
})
