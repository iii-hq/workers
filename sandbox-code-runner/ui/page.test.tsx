// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from './page'
import { FilesTab } from './src/page/FilesTab'
import { type ExecRecords, parseRecords, useExecRecords } from './src/page/records'
import { parseSandboxList } from './src/page/store'
import { SandboxPage as Page } from './src/page/SandboxPage'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    PageShell: box,
    PageBody: box,
    PageMain: box,
    PageSidebar: box,
    PageHeader: ({ actions }: { actions: ReactNode }) => <div>{actions}</div>,
    Button: 'button',
    EmptyState: () => null,
    Eyebrow: box,
    LiveBadge: () => null,
    Badge: box,
    Tabs: box,
    TabsList: box,
    TabsTrigger: box,
    TabsContent: ({ value, children }: { value: string; children: ReactNode }) => (value === 'overview' ? children : null),
    Dialog: () => null,
    DialogContent: box,
    DialogTitle: box,
    DialogDescription: box,
    Input: () => null,
    CodeEditor: ({ value, onChange }: { value: string; onChange: (text: string) => void }) => (
      <textarea value={value} readOnly onInput={(event) => onChange(event.currentTarget.value)} />
    ),
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: () => null,
    uiClasses: {},
  }
})

vi.mock('./src/function-call-message', () => ({ createSandboxCodeRunnerRenderers: () => [] }))
vi.mock('./src/sandbox-family', () => ({ createSandboxFamilyRenderer: () => ({}) }))
vi.mock('./src/page/CreateDialog', () => ({ CreateDialog: () => null }))
vi.mock('./src/page/RunCodeDialog', () => ({ RunCodeDialog: () => null }))
vi.mock('./src/page/InvokeDialog', () => ({ InvokeDialog: () => null }))

it('resumes on the selected sandbox with one observer and waits for a new fleet before stop', async () => {
  const subscriptions = new Set<{ source: string }>()
  const observe = (source: string) => {
    const entry = { source }
    subscriptions.add(entry)
    return () => subscriptions.delete(entry)
  }
  const sources = () => [...subscriptions].map(({ source }) => source).sort()
  const data = { sandboxes: [{ sandbox_id: 'one' }, { sandbox_id: 'two' }] }
  const list = vi.fn().mockResolvedValue(data)
  const host = {
    iii: {
      browserId: 'tab',
      on: () => () => {},
      observe,
      call: async (id: string) => (id === 'sandbox::list' ? list() : {}),
    },
  } as unknown as Host
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const render = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <Page host={host} panelSide="left" tabId="test" />
        </Activity>,
      )
    })
  try {
    await render('visible')
    const second = () => container.querySelectorAll<HTMLButtonElement>('.cr-page-fleet-row')[1]
    const stop = () => container.querySelector<HTMLButtonElement>('[title^="sandbox::stop"]')!
    expect(sources()).toEqual(['sandbox-code-runner::on-event'])
    act(() => second().click())
    expect(stop().disabled).toBe(false)
    await render('hidden')
    expect(sources()).toEqual([])
    const next = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(next.promise)
    await render('visible')
    expect(sources()).toEqual(['sandbox-code-runner::on-event'])
    expect(second().getAttribute('aria-current')).toBe('true')
    expect(stop().disabled).toBe(true)
    await act(async () => next.resolve(data))
    expect(stop().disabled).toBe(false)
    expect(second().getAttribute('aria-current')).toBe('true')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('registers a resumable page', () => {
  const register = vi.fn()
  setup({
    pages: { register },
    functionCalls: { register: vi.fn() },
  } as unknown as Host)
  expect(register).toHaveBeenCalledWith(expect.objectContaining({ id: 'sandbox', resumable: true }))
})

it('reloads expanded folders and saves only the draft for the file still open', async () => {
  const first = Promise.withResolvers<unknown>()
  const subdir = Promise.withResolvers<unknown>()
  const write = Promise.withResolvers<unknown>()
  const save = vi.fn().mockReturnValue(write.promise)
  const folder = vi.fn().mockReturnValueOnce(subdir.promise).mockResolvedValue({ entries: [{ name: 'b' }] })
  const read = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue({ content: 'original' })
  const host = {
    iii: {
      call: async (id: string, args: { path: string }) => {
        if (id === 'sandbox::fs::write') return save(args)
        if (id === 'sandbox::fs::read') return read(args)
        if (args.path === '/sub') return folder()
        return { entries: [{ name: 'sub', is_dir: true }, { name: 'a' }] }
      },
    },
  } as unknown as Host
  const sandbox = parseSandboxList({ sandboxes: [{ sandbox_id: 'vm' }] })[0]
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <FilesTab host={host} sandbox={sandbox} fresh />
        </Activity>,
      )
    })
  const click = (label: string) =>
    act(async () => {
      const button = [...container.querySelectorAll('button')].find((item) => {
        const name = item.querySelector('.cr-page-tree-name') ?? item
        return name.textContent?.trim() === label
      })
      button!.click()
    })
  const editor = () => container.querySelector('textarea')!
  try {
    await show('visible')
    await click('sub')
    await click('a')
    await show('hidden')
    await show('visible')
    expect(folder).toHaveBeenCalledTimes(2)
    await act(async () => subdir.resolve({ entries: [] }))
    await click('b')
    await click('edit')
    act(() => {
      editor().value = 'draft'
      editor().dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => first.resolve({ content: 'a' }))
    expect(container.querySelector('.cr-page-filepane-path')?.textContent).toBe('/sub/b')
    await show('hidden')
    await show('visible')
    read.mockResolvedValueOnce({ content: 'changed' })
    await click('save')
    expect(save).not.toHaveBeenCalled()
    expect(editor().value).toBe('draft')
    await click('save')
    expect(save).toHaveBeenCalledWith({ sandbox_id: 'vm', path: '/sub/b', content: 'draft' })
    await click('a')
    await act(async () => write.resolve({}))
    expect(container.querySelector('.cr-page-filepane-path')?.textContent).toBe('/a')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('resumes from the stored history plus only edits made during that read', async () => {
  const initial = Array.from({ length: 50 }, (_, i) => ({ id: String(i), cmd: 'first' }))
  const next = Promise.withResolvers<unknown>()
  const get = vi.fn().mockResolvedValueOnce(initial).mockReturnValueOnce(next.promise).mockResolvedValue([])
  const save = vi.fn()
  const host = {
    iii: { call: async (id: string, args: unknown) => (id === 'state::get' ? get() : save(args)) },
  } as unknown as Host
  let timeline!: ExecRecords
  function History() {
    timeline = useExecRecords(host, 'vm')
    return null
  }
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const root = createRoot(document.createElement('div'))
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(<Activity mode={mode}><History /></Activity>)
    })
  try {
    await show('visible')
    expect(timeline.records).toHaveLength(50)
    await show('hidden')
    await show('visible')
    act(() => timeline.append(parseRecords([{ id: 'local', cmd: 'second' }])[0]))
    await act(async () => next.resolve([{ id: '49', cmd: 'updated' }, { id: 'remote', cmd: 'third' }]))
    expect(timeline.records.map((row) => row.cmd)).toEqual(['updated', 'third', 'second'])
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ key: 'vm', value: timeline.records }))
    await show('hidden')
    await show('visible')
    expect(timeline.records).toEqual([])
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('saves queued edits with the original sandbox history after switching', async () => {
  const first = Promise.withResolvers<unknown>()
  const retry = Promise.withResolvers<unknown>()
  const getA = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(retry.promise)
  const save = vi.fn()
  const host = {
    iii: {
      call: async (id: string, args: { key: string }) => {
        if (id === 'state::set') return save(args)
        return args.key === 'A' ? getA() : [{ id: 'b', cmd: 'other' }]
      },
    },
  } as unknown as Host
  let timeline!: ExecRecords
  function History({ vm }: { vm: string }) {
    timeline = useExecRecords(host, vm)
    return null
  }
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const root = createRoot(document.createElement('div'))
  try {
    await act(async () => root.render(<History vm="A" />))
    act(() => timeline.append(parseRecords([{ id: 'local', cmd: 'second' }])[0]))
    await act(async () => root.render(<History vm="B" />))
    await act(async () => first.reject(new Error('Unavailable')))
    expect(getA).toHaveBeenCalledTimes(2)
    expect(save).not.toHaveBeenCalled()
    await act(async () => retry.resolve([{ id: 'a', cmd: 'first' }]))
    expect(save).toHaveBeenCalledTimes(1)
    expect(save).toHaveBeenCalledWith({
      scope: 'sandbox-ui',
      key: 'A',
      value: parseRecords([{ id: 'a', cmd: 'first' }, { id: 'local', cmd: 'second' }]),
    })
    expect(timeline.records.map((row) => row.cmd)).toEqual(['other'])
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
