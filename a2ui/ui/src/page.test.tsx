// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { readLibrary, updateLibrary } from './library'
import { A2uiPage } from './page'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children, header }: { children: ReactNode; header: ReactNode }) => <div>{header}{children}</div>
  return {
    PageShell: Box, PageBody: Box, PageHeader: Box, PageSidebar: Box, PageMain: Box, List: Box, Select: Box,
    Badge: Box, EmptyState: Box, StatusPanel: Box, useConfirm: () => ({}),
    DropdownMenu: Box, DropdownMenuTrigger: Box, DropdownMenuContent: () => null,
    DropdownMenuGroup: Box, DropdownMenuLabel: Box, DropdownMenuItem: Box, DropdownMenuSeparator: Box,
    ListItem: ({ label, onClick }: { label: ReactNode; onClick(): void }) => (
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

const row = {
  surface_id: 'form', title: 'Form', revision: 1, updated_at_ms: 10, pinned: false,
  protocol_version: 'v0.9.1', catalog_id: 'test', component_count: 1, binding_count: 0,
}
const surface = {
  ...row, session_id: 'chat', created_at_ms: 1, bindings: [], history: [],
  components: [{ id: 'root', component: 'TextField', value: { path: '/name' } }],
  data_model: { name: 'initial' },
}

it('only keeps summaries and accepts newer revisions of existing rows in worker order', async () => {
  const other = { ...row, surface_id: 'other', updated_at_ms: 12 }
  const template = { template_id: 'first', title: 'Start', updated_at_ms: 3, data_model: {}, components: [] }
  const host = { iii: { call: async () => ({ surfaces: [other, row], templates: [template] }) } } as unknown as Host
  const library = await readLibrary(host, 'chat')
  const update = { ...surface, revision: 2, updated_at_ms: 11, pinned: true }
  const event = (rows: unknown[]) => ({
    scope: 'a2ui', key: 'chat', new_value: { session_id: 'chat', surfaces: rows, templates: [template] },
  })
  const unchanged = { ...surface, ...other }
  const next = updateLibrary(library, event([unchanged, update]), 'chat')!
  expect(next.surfaces[0]).toEqual({ ...row, revision: 2, updated_at_ms: 11, pinned: true })
  expect(next.surfaces[1]).toBe(other)
  expect(JSON.stringify(next)).not.toContain('data_model')
  expect(updateLibrary(next, event([unchanged, update]), 'chat')).toBe(next)
  expect(updateLibrary(next, event([unchanged, surface]), 'chat')).toBe(next)
  expect(updateLibrary(next, event([unchanged]), 'chat')).toBeUndefined()
  expect(updateLibrary(next, event([unchanged, update]), 'another')).toBeUndefined()
})

it('keeps typed text and subscribes once on return, with actions disabled until the reads finish', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  let observers = 0
  const list = { surfaces: [row] }
  let read = () => Promise.resolve(list)
  const host = { iii: {
    browserId: 'test', on: () => () => {},
    observe() {
      observers++
      return () => observers--
    },
    async call(id: string) {
      if (id === 'a2ui::surface::list') return read()
      if (id === 'a2ui::template::list') return { templates: [] }
      if (id === 'a2ui::surface::get') return { ...surface, data_model: { name: 'server' } }
      throw new Error(id)
    },
  } } as unknown as Host
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><A2uiPage host={host} tabId="tab" conversationId="chat" panelSide="left" /></Activity>,
  ))
  const input = () => container.querySelector<HTMLInputElement>('.a2ui-field input')!
  const actions = () => container.querySelector<HTMLButtonElement>('.a2ui-surface-actions button')!
  try {
    await show('visible')
    await act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), 'draft')
      input().dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(actions().disabled).toBe(false)
    await show('hidden')
    expect(observers).toBe(0)
    let finish!: (value: typeof list) => void
    read = () => new Promise((resolve) => { finish = resolve })
    await show('visible')
    expect(input().value).toBe('draft')
    expect(actions().disabled).toBe(true)
    await act(() => finish({ surfaces: [{ ...row }] }))
    expect(input().value).toBe('draft')
    expect(actions().disabled).toBe(false)
    expect(observers).toBe(1)
  } finally {
    await act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})

it.each(['template::list', 'surface::get'])('retries %s and restores edits for the same form only', async (failedRead) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  let failing = false
  let created = surface.created_at_ms
  let lists = 0
  const host = { iii: {
    browserId: 'test', on: () => () => {}, observe: () => () => {},
    async call(id: string) {
      if (failing && id === `a2ui::${failedRead}`) {
        const code = failedRead === 'surface::get' ? 'TIMEOUT' : 'invocation_failed'
        throw Object.assign(new Error('Read failed'), { code })
      }
      if (id === 'a2ui::surface::list') {
        lists++
        return { surfaces: [{ ...row }] }
      }
      if (id === 'a2ui::template::list') return { templates: [] }
      if (id === 'a2ui::surface::get') return { ...surface, created_at_ms: created }
      throw new Error(id)
    },
  } } as unknown as Host
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><A2uiPage host={host} tabId="tab" conversationId="chat" panelSide="left" /></Activity>,
  ))
  const input = () => container.querySelector<HTMLInputElement>('.a2ui-field input')
  try {
    await show('visible')
    await act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), 'draft')
      input()!.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await show('hidden')
    failing = true
    await show('visible')
    expect(input()).toBeNull()
    const retry = container.querySelector<HTMLButtonElement>('.a2ui-page-error button')!
    expect(retry.textContent).toBe('Retry')
    const beforeRetry = lists
    failing = false
    await act(() => retry.click())
    if (failedRead === 'surface::get') expect(lists).toBe(beforeRetry)
    expect(input()?.value).toBe('draft')
    expect(container.querySelector<HTMLButtonElement>('.a2ui-surface-actions button')!.disabled).toBe(false)
    await show('hidden')
    created++
    await show('visible')
    expect(input()?.value).toBe('initial')
  } finally {
    await act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})
