// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ComputerPage } from './index'
import { sessionRow } from './SessionRail'

vi.mock('@iii-dev/console-ui', () => {
  type Props = { children?: ReactNode; onClick?: () => void; label?: string; disabled?: boolean }
  const Box = ({ children }: Props) => <div>{children}</div>
  const Empty = () => null
  const Button = ({ label, onClick, children, disabled }: Props) => (
    <button type="button" onClick={onClick} disabled={disabled}>
      {label ?? children}
    </button>
  )
  return {
    PageShell: Box,
    Eyebrow: Box,
    StatusBar: Box,
    Badge: Box,
    LiveBadge: Empty,
    StatusPanel: Empty,
    PageSidebar: ({ header, children }: Props & { header: ReactNode }) => (
      <aside>
        {header}
        {children}
      </aside>
    ),
    PageHeader: ({ actions }: { actions: ReactNode }) => actions,
    Skeleton: Empty,
    StatusDot: Empty,
    Button,
    IconButton: Button,
    EmptyState: Empty,
    uiClasses: {},
    useConfirm: () => ({ dialog: null }),
    SegmentedControl: ({ onChange }: { onChange: (mode: string) => void }) =>
      (
        <button type="button" onClick={() => onChange('remote')}>
          Remote
        </button>
      ),
    Input: ({ value, onChange }: { value: string; onChange: (value: string) => void }) =>
      <input value={value} onChange={(e) => onChange(e.target.value)} />,
  }
})

const el = document.createElement('div')
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  localStorage.clear()
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }))
  root = createRoot(el)
})
afterEach(() => {
  act(() => root.unmount())
  vi.unstubAllGlobals()
})

const session = {
  session_id: 'desktop-1',
  os: 'linux',
  screen: { width: 1024, height: 768 },
  created_ms: 1,
  last_used_ms: 2,
  screencast_active: false,
  endpoint: 'wss://example.test:8000/guest/ws',
  coordinates: { supported: false },
}

function page() {
  const list = vi.fn(async () => ({ sessions: [session] }))
  const handlers = new Map<string, (event: unknown) => void>()
  const observers = new Set<string>()
  const call = vi.fn(async (id: string) => id === 'computer::sessions::list' ? list() : {})
  const host = {
    iii: {
      browserId: 'test',
      call,
      on(id: string, handler: (event: unknown) => void) {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe(id: string) {
        observers.add(id)
        return () => observers.delete(id)
      },
      addConnectionStateListener: () => () => {},
    },
  } as unknown as Host
  const render = (mode: 'hidden' | 'visible') =>
    act(async () =>
      root.render(
        <Activity mode={mode}>
          <ComputerPage host={host} />
        </Activity>,
      ),
    )
  return { list, handlers, observers, call, render }
}
const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.textContent === label)

it('keeps the launcher choice but waits for a checked session before Stop or streaming', async () => {
  const { list, handlers, observers, call, render } = page()
  expect(sessionRow(session)).not.toHaveProperty('endpoint')
  expect(sessionRow(session).location).toBe('example.test:8000')
  await render('visible')
  await act(async () => button('New desktop')?.click())
  await act(async () => button('Remote')?.click())
  expect(el.querySelector('input')).toBeTruthy()
  await render('hidden')
  expect(handlers.size + observers.size).toBe(0)
  let answer!: () => void
  list.mockImplementationOnce(() => new Promise((resolve) => {
    answer = () => resolve({ sessions: [{ ...session, coordinates: { supported: true } }] })
  }))
  await render('visible')
  expect(el.querySelector('input')).toBeTruthy()
  expect(handlers.size).toBe(2)
  expect(observers).toEqual(new Set(['computer::on-session-started', 'computer::on-session-stopped']))
  expect(el.textContent).toContain('Updating…')
  expect(button('Stop')?.disabled).toBe(true)
  await act(async () => el.querySelector<HTMLButtonElement>('.cp-ui-rail-pick')?.click())
  expect(el.querySelector('.cp-ui-doc-name')?.textContent).toBe('desktop-1')
  expect(call.mock.calls.some(([id]) => id.includes('screencast'))).toBe(false)
  await act(async () => answer())
  expect(button('Stop')?.disabled).toBe(false)
  expect(el.querySelector('[data-unmount-when-left]')).toBeTruthy()
  expect(call.mock.calls.filter(([id]) => id.endsWith('screencast::start'))).toHaveLength(1)
})

it('keeps an edited launcher when the first session arrives', async () => {
  const { render, handlers, list } = page()
  list.mockResolvedValueOnce({ sessions: [] })
  await render('visible')
  await act(async () => button('Remote')?.click())
  await act(async () => {
    const input = el.querySelector('input')!
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, 'ws://example.test')
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const event = [...handlers].find(([id]) => id.includes('::lifecycle::'))?.[1]
  await act(async () => event?.({ session_id: session.session_id }))
  expect(el.textContent).toContain(session.session_id)
  expect(el.querySelector('input')?.value).toBe('ws://example.test')
  expect(el.querySelector('[data-unmount-when-left]')).toBeTruthy()
})
