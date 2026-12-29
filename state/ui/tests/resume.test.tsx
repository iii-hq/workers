// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { StateManagerPage } from '../src/page'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Button = ({ children, disabled, onClick }: React.ComponentProps<'button'>) => (
    <button type="button" disabled={disabled} onClick={onClick}>{children}</button>
  )
  return {
    PageShell: Box, PageHeader: Box, PageSidebar: Box, StatusBar: Box, StatusDot: Box,
    StatusPanel: Box, List: Box, Button, IconButton: Button, KeyCombo: Box,
    Skeleton: Box, EmptyState: Box, LiveBadge: Box, ConfirmDialog: () => null,
    uiClasses: {}, useConfirm: () => ({}),
    ListItem: ({ label, onClick }: { label: ReactNode; onClick(): void }) => (
      <button type="button" onClick={onClick}>{label}</button>
    ),
    CodeEditor: ({ value, onChange }: { value: string; onChange(value: string): void }) => (
      <button type="button" onClick={() => onChange('42')}>{value}</button>
    ),
  }
})
vi.mock('../src/page/NewEntryDialog', () => ({ NewEntryDialog: () => null }))

it('keeps the selected key and draft while the scope and value are checked again', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  const handlers = new Map<string, (event: unknown) => void>()
  let observers = 0
  let value = 1
  let readScopes = () => Promise.resolve({ groups: ['orders'] })
  const host = { iii: {
    browserId: 'test',
    on(id: string, handler: (event: unknown) => void) {
      handlers.set(id, handler)
      return () => handlers.delete(id)
    },
    observe() {
      observers++
      return () => observers--
    },
    async call(id: string) {
      if (id === 'state::list_groups') return readScopes()
      if (id === 'state::list_keys') return { keys: ['total'] }
      if (id === 'state::get') return value
      throw new Error(id)
    },
  } } as unknown as Host
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><StateManagerPage host={host} /></Activity>,
  ))
  const button = (name: string) => Array.from(node.querySelectorAll('button')).find((b) => b.textContent === name)!
  try {
    await show('visible')
    for (const label of ['orders', 'total', '1']) await act(() => button(label).click())
    expect(button('save').disabled).toBe(false)
    await show('hidden')
    expect(observers).toBe(0)
    expect(handlers.size).toBe(0)
    value = 2
    let finish!: (result: { groups: string[] }) => void
    readScopes = () => new Promise((resolve) => { finish = resolve })
    await show('visible')
    expect(button('42')).toBeDefined()
    expect(button('save').disabled).toBe(true)
    expect(observers).toBe(2)
    expect(handlers.size).toBe(2)
    await act(() => finish({ groups: ['orders'] }))
    expect(button('save').disabled).toBe(false)
    expect(button('42')).toBeDefined()
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
