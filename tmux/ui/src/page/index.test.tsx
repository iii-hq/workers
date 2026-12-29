// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { createApi } from '../lib/api'
import { useTmuxOverview } from '../lib/live'
import type { OutputRouter } from '../lib/output-router'
import { TmuxPage } from './index'

const { target, moveTo } = vi.hoisted(() => ({ target: vi.fn(), moveTo: vi.fn() }))

vi.mock('./use-terminal', () => ({
  useTmuxTerminal: (props: { target: unknown }) => {
    target(props.target)
    return { status: 'idle', moveTo, sessionId: null }
  },
}))
vi.mock('./TerminalView', () => ({ TerminalView: () => null }))
vi.mock('@iii-dev/console-ui', () => {
  const wrap = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    PageShell: wrap, PageSidebar: wrap, PageBody: wrap, PageMain: wrap, Tabs: wrap, IconButton: () => null, StatusPanel: () => null,
    TabsList: wrap, TabsTrigger: wrap, TabsContent: wrap, Button: 'button', Chip: wrap,
    PageHeader: ({ description }: { description: ReactNode }) => <header>{description}</header>,
    EmptyState: () => null, LiveRegion: () => null, Eyebrow: wrap, StatusDot: () => null,
    uiClasses: {}, useConfirm: () => ({ dialog: null }),
  }
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
})

const sessions = (name: string, generated_at_ms: number) => ({
  tmux: { available: true },
  sessions: [{
    id: `$${generated_at_ms}`, name, attached: 0, console_attached: 0,
    windows: [{ id: '@1', index: 0, name: 'shell', panes: [] }],
  }],
  generated_at_ms,
})
const ports = { generated_at_ms: 1, listeners: [], composes: [], supported: true }

it('reopens read-only, attaches to the fresh target and takes only newer pushes', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const handlers = new Set<(value: unknown) => void>()
  let observers = 0
  const read = vi.fn(async () => sessions('first', 1))
  const host = {
    iii: {
      browserId: 'tab',
      on: (_id: string, handler: (value: unknown) => void) => {
        handlers.add(handler)
        return () => handlers.delete(handler)
      },
      observe: () => {
        observers++
        return () => observers--
      },
      call: async (id: string) => id === 'tmux::sessions::list' ? read() : ports,
    },
  } as unknown as Host
  const element = document.createElement('div')
  const root = createRoot(element)
  const render = async (show: boolean) => {
    await act(async () => root.render(show ? (
      <TmuxPage host={host} router={{} as OutputRouter} panelSide="right" tabId="test" />
    ) : null))
    expect(handlers.size).toBe(show ? 2 : 0)
    expect(observers).toBe(handlers.size)
  }
  try {
    await render(true)
    expect(target).toHaveBeenLastCalledWith({ session: '$1' })
    await render(false)
    target.mockClear()
    let answer!: (value: ReturnType<typeof sessions>) => void
    read.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
    await render(true)
    expect(element.textContent).toContain('Updating…')
    expect(element.querySelector<HTMLButtonElement>('[aria-label="Kill session first"]')?.disabled).toBe(true)
    act(() => element.querySelector<HTMLElement>('[title="first · 1 window"]')!.click())
    expect(moveTo).not.toHaveBeenCalled()
    expect(target.mock.calls.every(([value]) => value === null)).toBe(true)
    act(() => {
      for (const handler of handlers) {
        handler({ sessions: sessions('third', 3), ports })
        handler({ sessions: sessions('second', 2), ports })
      }
    })
    expect(target.mock.calls.every(([value]) => value === null)).toBe(true)
    await act(async () => answer(sessions('second', 2)))
    expect(target).not.toHaveBeenCalledWith({ session: '$2' })
    expect(target).toHaveBeenLastCalledWith({ session: '$3' })
    act(() => {
      for (const handler of handlers) handler({ sessions: sessions('second', 2), ports })
    })
    expect(element.textContent).toContain('third')
    expect(read).toHaveBeenCalledTimes(2)
  } finally {
    act(() => root.unmount())
  }
  expect(observers).toBe(0)
})

it('keeps each list current independently and shows diagnostics for one visit', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const handlers = new Set<(value: unknown) => void>()
  const tree = vi.fn(async () => ({ ...sessions('first', 1), tmux: { available: false, error: 'Check tmux' } }))
  const scan = vi.fn(async () => ports)
  const iii = {
    browserId: 'tab',
    call: (id: string) => id === 'tmux::sessions::list' ? tree() : scan(),
    on: (_id: string, handler: (value: unknown) => void) => {
      handlers.add(handler)
      return () => handlers.delete(handler)
    },
    observe: () => () => {},
  } as unknown as Host['iii']
  const api = createApi(iii)
  let current!: ReturnType<typeof useTmuxOverview>
  function Lists() {
    current = useTmuxOverview(iii, api)
    return null
  }
  const root = createRoot(document.createElement('div'))
  const timeout = Object.assign(new Error('Waiting'), { code: 'TIMEOUT' })
  try {
    await act(async () => root.render(<Lists />))
    expect(current.sessions?.tmux.error).toBe('Check tmux')
    await act(async () => {
      for (const handle of handlers) handle({
        sessions: { ...sessions('next', 2), tmux: { available: false, error: 'Check again' } }, ports,
      })
    })
    expect(current.sessions?.tmux.error).toBe('Check again')
    await act(async () => root.render(null))
    vi.useFakeTimers()
    tree.mockRejectedValueOnce(timeout)
    await act(async () => root.render(<Lists />))
    expect(current.sessions?.tmux.error).toBeNull()
    expect(current.fresh).toBe(false)
    await act(async () => {
      for (const handle of handlers) handle({ sessions: sessions('next', 3), ports })
    })
    await act(async () => { await vi.advanceTimersByTimeAsync(1001) })
    expect(current.fresh).toBe(true)
    expect(current.sessions?.generated_at_ms).toBe(3)
    scan.mockRejectedValueOnce(timeout)
    await act(async () => current.refresh())
    expect(current.ports).toEqual({ ...ports, error: null })
    tree.mockRejectedValueOnce(timeout)
    scan.mockRejectedValueOnce(new Error('Unavailable'))
    await act(async () => current.refresh())
    expect(current.ports).toBeNull()
    expect(current.portsFresh).toBe(false)
    expect(current.sessions).not.toBeNull()
    tree.mockRejectedValueOnce(new Error('Unavailable'))
    await act(async () => current.refresh())
    expect(current.sessions).toBeNull()
    expect(current.fresh).toBe(false)
    expect(current.portsFresh).toBe(true)
  } finally {
    act(() => root.unmount())
  }
  expect(handlers.size).toBe(0)
})
