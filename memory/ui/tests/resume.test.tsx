// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { MemoryPage } from '../src/page'
import { parseMemory } from '../src/page/memory-data'
import { applyEdit } from '../src/page/useMemoryLive'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Null = () => null
  return {
    Button: 'button',
    List: Box,
    ListItem: Null,
    PageHeader: Box,
    PageShell: Box,
    PageSidebar: Box,
    Badge: Box,
    Panel: Box,
    PanelHeader: Box,
    EmptyState: Null,
    SegmentedControl: Null,
    Input: Null,
    Skeleton: Null,
    uiClasses: {},
    useConfirm: () => ({}),
    CodeEditor: ({ value, onChange }: { value: string; onChange: (s: string) => void }) => (
      <button type="button" onClick={() => onChange('draft')}>{value}</button>
    ),
  }
})

it('keeps a rule draft, waits for fresh reads and observes each source once after Activity', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  let resolve: (value: unknown) => void = () => {}
  let rules: Promise<unknown> = Promise.resolve({ rules: [{ name: 'style', content: 'original' }] })
  const sources = new Set<string>()
  const iii = {
    call: async (fn: string) => {
      if (fn === 'memory::bank::list') return { banks: [{ name: 'main' }] }
      if (fn === 'memory::rule::list') return rules
      return {}
    },
    on: () => () => {},
    observe: (source: unknown, target: string) => {
      const id = JSON.stringify([source, target])
      sources.add(id)
      return () => sources.delete(id)
    },
  }
  const host = { iii } as unknown as Host
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => root.render(<Activity mode={mode}><MemoryPage host={host} /></Activity>))
  const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.textContent === label)!
  try {
    await show('visible')
    await act(async () => button('original').click())
    expect(sources.size).toBe(9)
    await show('hidden')
    expect(sources.size).toBe(0)
    rules = new Promise((done) => { resolve = done })
    await show('visible')
    expect(button('save').disabled).toBe(true)
    await act(async () => resolve({ rules: [{ name: 'style', content: 'external' }] }))
    expect(button('draft')).toBeDefined()
    expect(button('save').disabled).toBe(false)
    expect(sources.size).toBe(9)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('orders complete lists by update time and rereads for changed counts or a partial page', () => {
  const first = parseMemory({ id: 'a', text: 'a', updated_at: 2, created_at: 1, revision: 1 })!
  const second = { ...first, id: 'b', text: 'b', updated_at: 1 }
  const data = { query: '', memories: [first, second], total: 2, rules: [], tags: [] }
  const memory = { ...second, text: 'edited', updated_at: 3, revision: 2 }
  const event = { event_type: 'updated', bank: 'main', memory }
  const updated = applyEdit(data, event, 'main')!
  expect(updated.memories).toEqual([memory, first])
  expect(applyEdit(updated, event, 'main')).toBe(updated)
  expect(applyEdit(updated, { ...event, memory: second }, 'main')).toBe(updated)
  expect(applyEdit(data, { ...event, memory: { ...memory, pinned: true } }, 'main')).toBeUndefined()
  expect(applyEdit({ ...data, total: 3 }, event, 'main')).toBeUndefined()
  expect(applyEdit(data, event, 'other')).toBeUndefined()
})
