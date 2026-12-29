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
    LiveBadge: Null,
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
    Checkbox: Null,
    Chip: Box,
    Input: ({ value, onChange, 'aria-label': label }: {
      value: string
      onChange: (value: string) => void
      'aria-label': string
    }) => <input aria-label={label} value={value} onChange={(event) => onChange(event.target.value)} />,
    StatusPanel: ({ action, detail }: { action: ReactNode; detail: string }) => <div>{detail}{action}</div>,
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

it('reads the facts of a reopened bank and keeps edits through filtering and search refresh', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem('memory-ui:page:panel', JSON.stringify('memories'))
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  const fact = { id: 'a', text: 'original', updated_at: 2, created_at: 1, revision: 1 }
  const page = { memories: [fact], total: 1 }
  const read = vi.fn().mockResolvedValue(page)
  const recall = vi.fn().mockResolvedValue({ bank: 'main', memories: [{ memory: fact, score: 1 }] })
  const call = vi.fn(async (fn: string, payload: unknown) => {
    if (fn === 'memory::bank::list') return { banks: [{ name: 'main' }] }
    if (fn === 'memory::list') return read(payload)
    if (fn === 'memory::tags') return { tags: [{ tag: 'test', count: 1 }] }
    if (fn === 'memory::recall') return recall(payload)
    return {}
  })
  const host = { iii: { call, on: () => () => {}, observe: () => () => {} } } as unknown as Host
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => root.render(<Activity mode={mode}><MemoryPage host={host} /></Activity>))
  const click = (selector: string) => act(async () => container.querySelector<HTMLButtonElement>(selector)!.click())
  const input = (label: string) => container.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!
  const type = (label: string, text: string) => act(async () => {
    const el = input(label)
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(el, text)
    el.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const submit = (label: string) => act(async () => {
    input(label).form!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
  })
  try {
    await show('visible')
    expect(container.textContent).toContain('original')
    await act(async () => root.render(null))
    let finish!: (value: unknown) => void
    read.mockImplementationOnce(() => new Promise((done) => { finish = done }))
    await show('visible')
    expect(container.textContent).not.toContain('original')
    await act(async () => finish(page))
    await click('button[aria-label="edit memory"]')
    await type('edit memory', 'draft')
    read.mockRejectedValueOnce(new Error('Unavailable'))
    await click('.mem-ui-tagbtn')
    expect(container.textContent).toContain('Unavailable')
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === 'retry')!.click())
    expect(input('edit memory').value).toBe('draft')
    await type('search memories', 'original')
    await submit('search memories')
    await type('search memories', 'next query')
    await show('hidden')
    recall.mockImplementationOnce(() => new Promise((done) => { finish = done }))
    await show('visible')
    expect(recall).toHaveBeenLastCalledWith({ bank: 'main', query: 'original', limit: 50 })
    expect(container.querySelector<HTMLButtonElement>('button[aria-label="pin memory"]')!.disabled).toBe(true)
    await act(async () => finish({ bank: 'main', memories: [{ memory: { ...fact, revision: 2 }, score: 1 }] }))
    expect(input('edit memory').value).toBe('draft')
    await submit('edit memory')
    expect(call).toHaveBeenCalledWith('memory::update', {
      bank: 'main', id: 'a', text: 'draft', expected_memory: { revision: 1 },
    })
  } finally {
    act(() => root.unmount())
    container.remove()
    localStorage.removeItem('memory-ui:page:panel')
    vi.unstubAllGlobals()
  }
})

it('offers retry beside the bank rail in a narrow pane', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const width = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 360, 600))
  const container = document.createElement('div')
  const root = createRoot(container)
  const banks = vi.fn().mockRejectedValueOnce(new Error('Unavailable')).mockResolvedValue({ banks: [] })
  const call = async (fn: string) => fn === 'memory::bank::list' ? banks() : {}
  const host = { iii: { call, on: () => () => {}, observe: () => () => {} } } as unknown as Host
  try {
    await act(async () => root.render(<MemoryPage host={host} />))
    expect(container.querySelector('.mem-ui-doc')).toBeNull()
    expect(container.textContent).toContain('Unavailable')
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === 'retry')!.click())
    expect(banks).toHaveBeenCalledTimes(2)
  } finally {
    act(() => root.unmount())
    width.mockRestore()
    vi.unstubAllGlobals()
  }
})
