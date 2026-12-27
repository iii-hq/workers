import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-workers/terminal-font', () => ({
  useTerminalFontSize: () => [13, () => undefined],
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

const container = {
  appendChild: () => undefined,
  getBoundingClientRect: () => ({ width: 800, height: 400 }),
} as never

beforeEach(async () => {
  vi.resetModules()
  shared.props = null
  roots.rendered = []
  roots.unmounts = 0
  roots.fail = null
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
  const pane = mount(useTerminalSession, {
    paneId: 'pane-1',
    root: '/repo',
    visible: true,
    router: createTerminalOutputRouter(host),
    leaseStore: null,
    storageKey: 'shared',
    connectionCoordinator: coordinator,
  })
  pane.result.setContainer(container)
  return { pane, importModule }
}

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

  it('follows the bottom on output once its handle arrives', () => {
    mountPane()
    const handle = fakeHandle(true)
    capturedRef()(handle)
    // Ready: it subscribes to the terminal's own input and scrolling.
    expect(handle.onData).toHaveBeenCalledOnce()
    expect(handle.onScroll).toHaveBeenCalledOnce()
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

  it('changes the type without mounting another terminal', () => {
    mountPane()
    const handle = fakeHandle(true)
    capturedRef()(handle)
    // The size it was mounted with may be old by the time it is ready.
    const element = roots.rendered.at(-1) as {
      props: { children: { props: { fontSize: number } } }
    }
    expect(element.props.children.props.fontSize).toBe(13)
    expect(roots.unmounts).toBe(0)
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
