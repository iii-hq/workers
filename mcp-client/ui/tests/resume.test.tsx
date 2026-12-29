// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { McpServersPage } from '../src/McpServersPage'
import { useServers } from '../src/use-servers'
import { list, server } from './fixtures/servers'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Null = () => null
  return {
    Button: 'button',
    List: Box,
    PageBody: Box,
    PageHeader: Null,
    PageMain: Box,
    PageShell: Box,
    PageSidebar: Box,
    StatusBar: Box,
    StatusDot: Null,
    ListItem: Null,
    LiveRegion: Null,
    Skeleton: Null,
    useConfirm: () => ({}),
  }
})
vi.mock('../src/ImportDialog', () => ({ ImportDialog: () => null }))
vi.mock('../src/ServerContents', () => ({ ServerContents: () => null }))
vi.mock('../src/ConnectionView', () => ({ ConnectionView: () => null }))

it('keeps the selected server through Activity and recalls only names and states on a new visit', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const sources = new Set<string>()
  const reply = list([server({ state: 'needs_login', login: { pending: true, expires_at: Date.now() + 60000 } })])
  let reading = Promise.resolve(list([server({ state: 'needs_login' })]))
  const iii = {
    call: async (fn: string) => {
      if (fn === 'mcp-client::servers::list') return reading
      if (fn === 'engine::functions::list') return { functions: [] }
      if (fn === 'configuration::get') return { value: { mcpServers: { linear: { env: { KEY: 'private' } } } } }
      return { id: fn }
    },
    on: () => () => {},
    observe: (source: unknown) => {
      const key = JSON.stringify(source)
      expect(sources.has(key)).toBe(false)
      sources.add(key)
      return () => sources.delete(key)
    },
  }
  const host = { iii } as unknown as Host
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => root.render(<Activity mode={mode}><McpServersPage host={host} /></Activity>))
  const row = () => container.querySelector<HTMLButtonElement>('.mcp-ui-pick')!
  try {
    await show('visible')
    await act(async () => row().click())
    expect(row().getAttribute('aria-current')).toBe('true')
    expect(container.querySelector('[data-unmount-when-left]')).toBeNull()
    await show('hidden')
    expect(sources.size).toBe(0)
    reading = Promise.resolve(reply)
    await show('visible')
    expect(sources.size).toBe(3)
    expect(row().getAttribute('aria-current')).toBe('true')
    expect(container.querySelector('[data-unmount-when-left]')).not.toBeNull()
    await act(async () => root.render(null))
    reading = new Promise(() => {})
    await show('visible')
    expect(row().textContent).toBe('linearNeeds sign-in')
    expect(container.textContent).toContain('Updating…')
    expect(container.querySelector('.mcp-ui-fix')).toBeNull()
    expect(container.querySelector('[data-unmount-when-left]')).toBeNull()
    function ReadAgain() {
      const data = useServers(host)
      return <span>{JSON.stringify(data)}</span>
    }
    await act(async () => root.render(<ReadAgain />))
    const recalled = JSON.parse(container.textContent ?? '')
    expect(recalled.overview).toEqual([{ name: 'linear', state: 'needs_login' }])
    expect(recalled).toMatchObject({ list: null, config: null, functions: {}, fresh: false })
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
