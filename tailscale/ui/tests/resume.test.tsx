// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TailscalePage } from '../src/page'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children, actions }: { children: ReactNode; actions: ReactNode }) => <div>{children}{actions}</div>
  return {
    PageShell: Box, PageBody: Box, PageHeader: Box, PageMain: Box, PageSidebar: Box, List: Box,
    Card: Box, CardHeader: Box, CardBody: Box, Badge: Box, Chip: Box, Skeleton: Box, StatusDot: Box,
    StatusPanel: Box, IconButton: Box, EmptyState: Box, ConfirmDialog: () => null, uiClasses: {},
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
    await act(() => finish({ ...prefs, hostname: 'server' }))
    expect(input().value).toBe('draft')
    expect(button('Save').disabled).toBe(false)
    expect(commands).toBe(1)
  } finally {
    await act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})
