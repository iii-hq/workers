// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import setup from '../../page'
import type { ComputerDisplay } from '../lib/computer'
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
    StatusDot: ({ pulse }: { pulse?: boolean }) => (pulse ? <span>Streaming</span> : null),
    Button,
    IconButton: Button,
    EmptyState: Empty,
    uiClasses: {},
    useConfirm: () => ({ dialog: null }),
    SegmentedControl: ({ onChange }: { onChange: (mode: string) => void }) => (
      <>
        <button type="button" onClick={() => onChange('remote')}>
          Remote
        </button>
        <button type="button" onClick={() => onChange('sandbox')}>
          Sandbox
        </button>
      </>
    ),
    Select: ({
      value,
      onChange,
      options,
    }: {
      value?: string
      onChange: (next: string) => void
      options: { value: string; label: string }[]
    }) => (
      <select aria-label="Display" value={value ?? ''} onChange={(e) => onChange(e.target.value)}>
        <option value="">Choose</option>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    ),
    Input: ({ value, onChange }: { value: string; onChange: (value: string) => void }) => (
      <input value={value} onChange={(e) => onChange(e.target.value)} />
    ),
  }
})

const el = document.createElement('div')
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  localStorage.clear()
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }))
  document.body.append(el)
  root = createRoot(el)
})
afterEach(() => {
  act(() => root.unmount())
  el.remove()
  vi.unstubAllGlobals()
})

const session = {
  session_id: 'desktop-1',
  os: 'linux',
  screen: { width: 1024, height: 768 },
  created_ms: 1,
  last_used_ms: 2,
  screencast_active: true,
  endpoint: 'wss://example.test:8000/guest/ws',
  coordinates: { supported: false },
}

function page() {
  const list = vi.fn(async () => ({ sessions: [session] }))
  const handlers = new Map<string, (event: unknown) => void>()
  const observers = new Set<string>()
  const displays = vi.fn(async (): Promise<{ displays: ComputerDisplay[] }> => ({ displays: [] }))
  const catalog = vi.fn(async () => ({ images: [{ name: 'desktop' }, { name: 'work' }] }))
  const call = vi.fn(async (id: string) => {
    if (id === 'computer::sessions::list') return list()
    if (id === 'computer::displays') return displays()
    if (id === 'sandbox::catalog::list') return catalog()
    return {}
  })
  const host = {
    pages: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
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
  setup(host)
  const registration = vi.mocked(host.pages.register).mock.calls[0][0]
  expect(registration.resumable).toBe(true)
  const Page = registration.render
  const render = (mode: 'hidden' | 'visible') =>
    act(async () =>
      root.render(
        <Activity mode={mode}>
          <Page panelSide="left" tabId="test" />
        </Activity>,
      ),
    )
  return { list, handlers, observers, call, render, displays, catalog }
}
const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.textContent === label)

it('keeps the launcher choice but waits for a checked session before Stop or streaming', async () => {
  const { list, handlers, observers, call, render } = page()
  expect(sessionRow(session)).not.toHaveProperty('endpoint')
  expect(sessionRow(session).location).toBe('example.test:8000')
  await render('visible')
  expect(el.textContent).toContain('Streaming')
  await act(async () => button('New desktop')?.click())
  await act(async () => button('Remote')?.click())
  expect(el.querySelector('input')).toBeTruthy()
  await render('hidden')
  expect(handlers.size + observers.size).toBe(0)
  let answer!: () => void
  list.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = () => resolve({ sessions: [{ ...session, coordinates: { supported: true } }] })
      }),
  )
  await render('visible')
  expect(el.querySelector('input')).toBeTruthy()
  expect(handlers.size).toBe(2)
  expect(observers).toEqual(new Set(['computer::on-session-started', 'computer::on-session-stopped']))
  expect(el.textContent).toContain('Updating…')
  expect(el.textContent).not.toContain('Streaming')
  expect(button('Stop')?.disabled).toBe(true)
  await act(async () => el.querySelector<HTMLButtonElement>('.cp-ui-rail-pick')?.click())
  expect(el.querySelector('.cp-ui-doc-name')?.textContent).toBe('desktop-1')
  expect(call.mock.calls.some(([id]) => id.includes('screencast'))).toBe(false)
  await act(async () => answer())
  expect(button('Stop')?.disabled).toBe(false)
  expect(el.querySelector('[data-unmount-when-left]')).toBeTruthy()
  expect(call.mock.calls.filter(([id]) => id.endsWith('screencast::start'))).toHaveLength(1)

  await act(async () => root.render(null))
  list.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = () => resolve({ sessions: [session] })
      }),
  )
  await render('visible')
  expect(el.querySelector('.cp-ui-rail-pick')).toBeNull()
  await act(async () => answer())
  expect(el.querySelector('.cp-ui-rail-pick')).toBeTruthy()
})

it('pauses the desktop and Stop when a lifecycle read fails, then resumes on a successful read', async () => {
  const { render, handlers, list } = page()
  list.mockResolvedValue({ sessions: [{ ...session, coordinates: { supported: true } }] })
  await render('visible')
  const changed = [...handlers].find(([id]) => id.includes('::lifecycle::'))![1]
  const update = () => act(async () => changed({ session_id: session.session_id }))
  const viewport = () => el.querySelector('.cp-ui-vp-frame')
  expect(viewport()).toBeTruthy()
  expect(button('Stop')?.disabled).toBe(false)

  list.mockRejectedValueOnce(new Error('Session list unavailable'))
  await update()
  expect(viewport()).toBeNull()
  expect(el.textContent).not.toContain('Streaming')
  const stops = [...el.querySelectorAll('button')].filter((b) => b.textContent === 'Stop')
  expect(stops).toHaveLength(2)
  expect(stops.every((b) => b.disabled)).toBe(true)

  await update()
  expect(viewport()).toBeTruthy()
  expect(button('Stop')?.disabled).toBe(false)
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

const display = { index: 0, name: 'Left', builtin: false, primary: true, width: 1280, height: 800 }
const right = { ...display, index: 1, primary: false, name: 'Right' }

it.each([
  { change: 'replaced', next: [{ ...display, name: 'Other' }, right] },
  { change: 'ambiguous', next: [display, { ...right, name: display.name }] },
])('asks for another display choice when the mapping is $change', async ({ next }) => {
  const { displays, render, list } = page()
  list.mockResolvedValue({ sessions: [] })
  displays.mockResolvedValueOnce({ displays: [display, right] }).mockResolvedValueOnce({ displays: next })
  const select = () => el.querySelector<HTMLSelectElement>('select')!
  const choose = () =>
    act(async () => {
      select().value = '0'
      select().dispatchEvent(new Event('change', { bubbles: true }))
    })
  await render('visible')
  await choose()
  expect(select().value).toBe('0')
  expect(button('Start desktop')?.disabled).toBe(false)
  await render('hidden')
  await render('visible')
  expect(select().value).toBe('')
  expect(button('Start desktop')?.disabled).toBe(true)
  await choose()
  expect(button('Start desktop')?.disabled).toBe(false)
})

it('waits for an explicit image choice when the chosen image leaves the catalog', async () => {
  const { catalog, render, list } = page()
  list.mockResolvedValue({ sessions: [] })
  await render('visible')
  await act(async () => button('Sandbox')?.click())
  const radio = (value: string) => el.querySelector<HTMLInputElement>(`input[value="${value}"]`)!
  await act(async () => radio('work').click())
  expect(radio('work').checked).toBe(true)
  await render('hidden')
  catalog.mockResolvedValueOnce({ images: [{ name: 'desktop' }] })
  await render('visible')
  expect(radio('desktop').checked).toBe(false)
  expect(button('Start desktop')?.disabled).toBe(true)
  await act(async () => radio('desktop').click())
  expect(button('Start desktop')?.disabled).toBe(false)
})
