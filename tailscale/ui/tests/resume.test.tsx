// @vitest-environment jsdom
import type { Host, PageCommand } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TailscalePage } from '../src/page'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children, actions }: { children: ReactNode; actions: ReactNode }) => <div>{children}{actions}</div>
  return {
    PageShell: Box, PageBody: Box, PageHeader: Box, PageMain: Box, PageSidebar: Box, List: Box,
    Card: Box, CardHeader: Box, CardBody: Box, Badge: Box, Chip: Box, Skeleton: Box, StatusDot: Box,
    StatusPanel: Box, SegmentedControl: Box, Table: Box, TableBody: Box, TableCell: Box,
    TableFrame: Box, TableHead: Box, TableHeader: Box, TableRow: Box, TableViewport: Box,
    IconButton: ({ label, disabled, onClick }: React.ComponentProps<'button'> & { label: string }) => (
      <button type="button" disabled={disabled} onClick={onClick}>{label}</button>
    ),
    EmptyState: Box, ConfirmDialog: () => null, uiClasses: {},
    ListItem: ({ label, onClick }: { label: string; onClick(): void }) => (
      <button type="button" onClick={onClick}>{label}</button>
    ),
    Button: ({ children, disabled, onClick }: React.ComponentProps<'button'>) => (
      <button type="button" disabled={disabled} onClick={onClick}>{children}</button>
    ),
    Input: ({ value, onChange }: { value: string; onChange(value: string): void }) => (
      <input value={value} onChange={(event) => onChange(event.target.value)} />
    ),
  }
})

it('keeps the preference draft and waits for the settings read before allowing Save', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const prefs = { hostname: 'old', advertise_routes: [] }
  let read = () => Promise.resolve(prefs)
  let commands = 0
  const host = { iii: {
    browserId: 'test', on: () => () => {},
    async call(id: string) {
      if (id === 'tailscale::status') return { online: true, tailnet: 'home', tailscale_ips: [], routes: [], health: [] }
      if (id === 'tailscale::configuration') return { default_https_port: 443 }
      if (id === 'tailscale::prefs::get') return read()
      throw new Error(id)
    },
  } } as unknown as Host
  const api = { register: () => {
    commands++
    return () => { commands-- }
  } }
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><TailscalePage panelSide="left" tabId="test" host={host} commands={api} /></Activity>,
  ))
  const input = () => container.querySelector('input')!
  const button = (label: string) => Array.from(container.querySelectorAll('button')).find((b) => b.textContent === label)!
  try {
    await show('visible')
    await act(() => button('Settings').click())
    await act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), 'draft')
      input().dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(button('Save').disabled).toBe(false)
    await show('hidden')
    expect(commands).toBe(0)
    let finish!: (value: typeof prefs) => void
    read = () => new Promise((resolve) => { finish = resolve })
    await show('visible')
    expect(input().value).toBe('draft')
    expect(button('Save').disabled).toBe(true)
    expect(container.textContent).not.toContain('Tailscale SSH server')
    await act(() => finish({ ...prefs, hostname: 'server' }))
    expect(input().value).toBe('draft')
    expect(button('Save').disabled).toBe(false)
    expect(container.textContent).toContain('Tailscale SSH server')
    expect(commands).toBe(1)
  } finally {
    await act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})

it('shows link actions only for a matching route in the latest status', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const route = { host: 'node.ts.net', mode: 'serve', target: 'localhost:1234', port: 443, path: '/', url: 'https://node.ts.net/' }
  const status = { online: true, routes: [route], tailscale_ips: [], health: [] }
  let read = () => Promise.resolve(status)
  const call = vi.fn(async (id: string) => {
    if (id === 'tailscale::status') return read()
    if (id === 'tailscale::configuration') return { default_https_port: 443 }
    if (id === 'tailscale::share') return { ...route, stage: 'ready', https_port: 443, qr_svg: '' }
    return {}
  })
  const host = { iii: { browserId: 'test', on: () => () => {}, call } } as unknown as Host
  let commands: readonly PageCommand[] = []
  const api = { register: (items: readonly PageCommand[]) => {
    commands = items
    return () => { commands = [] }
  } }
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><TailscalePage panelSide="left" tabId="test" host={host} commands={api} /></Activity>,
  ))
  const command = (id: string) => commands.find((item) => item.id === id)!
  const button = (label: string) => Array.from(container.querySelectorAll('button')).find((b) => b.textContent === label)
  const check = (shown: boolean) => {
    for (const id of ['copy', 'open', 'stop']) expect(command(id).enabled?.()).toBe(shown)
    expect(!!container.querySelector('img')).toBe(shown)
    expect(!!button('Stop route')).toBe(shown)
  }
  try {
    await show('visible')
    await act(() => button('Share')!.click())
    await act(() => button('Create link')!.click())
    check(true)
    await show('hidden')
    let finish!: (value: typeof status) => void
    read = () => new Promise((resolve) => { finish = resolve })
    await show('visible')
    check(false)
    await act(() => finish({ ...status, routes: [{ ...route, target: 'localhost:5678' }] }))
    check(false)
    await act(() => command('stop').run())
    expect(call.mock.calls.map(([id]) => id)).not.toContain('tailscale::share::stop')
    await act(() => button(`Stop ${route.url}`)!.click())
    expect(call.mock.calls.map(([id]) => id)).toContain('tailscale::serve::remove')
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
