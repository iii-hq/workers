// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { CronSchedulesPage } from '.'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children, actions }: { children: ReactNode; actions: ReactNode }) => <div>{children}{actions}</div>
  const Button = ({ children, disabled, onClick }: React.ComponentProps<'button'>) => (
    <button type="button" disabled={disabled} onClick={onClick}>{children}</button>
  )
  return {
    PageShell: Box, PageHeader: Box, PageBody: Box, PageMain: Box, EmptyState: Box, Skeleton: Box,
    PageSidebar: Box, Eyebrow: Box, Input: Box,
    StatusPanel: ({ action }: { action: ReactNode }) => <div>{action}</div>,
    Select: ({ onChange, 'aria-label': label }: { onChange(value: string): void; 'aria-label': string }) => (
      <button type="button" onClick={() => onChange('call')}>{label}</button>
    ),
    Selector: ({ onChange }: { onChange(value: string): void }) => (
      <button type="button" onClick={() => onChange('demo::run')}>Choose target</button>
    ),
    CodeEditor: ({ onChange, value }: { onChange(value: string): void; value: string }) => (
      <button type="button" onClick={() => onChange('{"demo":1}')}>{value}</button>
    ),
    ShadcnTabs: Box, ShadcnTabsContent: Box, ShadcnTabsList: Box, ShadcnTabsTrigger: Box, SegmentedControl: Box,
    SearchField: Box, IconButton: Button, Button, uiClasses: {}, TableViewport: Box, TableFrame: Box,
    Table: Box, TableHeader: Box, TableHead: Box, TableRow: Box, TableCell: Box, TableBody: Box, StatusDot: Box,
    ShadcnDropdownMenu: Box, ShadcnDropdownMenuContent: Box, ShadcnDropdownMenuTrigger: Box,
    ShadcnDropdownMenuSeparator: Box, ShadcnDropdownMenuGroup: Box, ShadcnDropdownMenuItem: Button, Badge: Box,
  }
})

it('keeps the composer and checks the schedules before enabling removal on return', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  let observers = 0
  const sessions = { sessions: [{ session_id: 'chat', title: 'Morning reminder' }] }
  const system = { observers: [{
    id: 'sys', function_id: 'cron::on-tick', target: 'demo::run', state: 'suspended',
    args: { expression: '0 0 9 * * *' },
  }] }
  let readSystem = () => Promise.resolve(system)
  let read = () => Promise.resolve(sessions)
  const host = {
    chat: { composerModel: () => 'test' },
    iii: {
      browserId: 'test', on: () => () => {},
      observe() {
        observers++
        return () => observers--
      },
      async call(id: string) {
        if (id === 'session::list') return read()
        if (id === 'engine::observers::list') return readSystem()
        if (id === 'harness::observers::list') return { observers: [{
          observer_id: 'schedule', function_id: 'cron::on-tick', label: 'Daily report',
          args: { expression: '0 0 9 * * *' },
        }] }
        return {}
      },
    },
  } as unknown as Host
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><CronSchedulesPage host={host} /></Activity>,
  ))
  const button = (name: string) => Array.from(node.querySelectorAll('button')).find((b) => b.textContent === name)!
  try {
    await show('visible')
    await act(() => button('Check the build hourly').click())
    const draft = node.querySelector('textarea')!.value
    expect(draft).toContain('build')
    expect(button('Remove').disabled).toBe(false)
    expect(node.textContent).toContain('Morning reminder')
    expect(node.textContent).toContain('Suspended')
    await show('hidden')
    expect(observers).toBe(0)
    let finish!: (value: typeof sessions) => void
    read = () => new Promise((resolve) => { finish = resolve })
    let finishSystem!: (value: typeof system) => void
    const pending = new Promise<typeof system>((resolve) => { finishSystem = resolve })
    readSystem = () => pending
    await show('visible')
    expect(node.querySelector('textarea')!.value).toBe(draft)
    expect(node.textContent).toContain('Daily report')
    expect(node.textContent).not.toContain('Morning reminder')
    expect(node.textContent).not.toContain('Suspended')
    expect(button('Remove').disabled).toBe(true)
    expect(observers).toBe(2)
    await act(() => {
      finish(sessions)
      finishSystem(system)
    })
    expect(node.textContent).toContain('Morning reminder')
    expect(node.textContent).toContain('Suspended')
    expect(button('Remove').disabled).toBe(false)
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('checks the target again and keeps the payload through a catalog retry', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  const catalog = { functions: [{ function_id: 'demo::run' }] }
  let read = () => Promise.resolve(catalog)
  const call = vi.fn(async (id: string) => id === 'engine::functions::list' ? read() : {})
  const host = {
    chat: { composerModel: () => 'test' },
    iii: { browserId: 'test', call, on: () => () => {}, observe: () => () => {} },
  } as unknown as Host
  const show = (mode: 'visible' | 'hidden') => act(() => root.render(
    <Activity mode={mode}><CronSchedulesPage host={host} /></Activity>,
  ))
  const button = (label: string) => Array.from(node.querySelectorAll('button')).find((b) => b.textContent === label)!
  try {
    await show('visible')
    for (const label of ['New schedule', 'Task delivery', 'Choose target', '{}']) {
      await act(() => button(label).click())
    }
    expect(button('Create schedule').disabled).toBe(false)
    await show('hidden')
    let reject!: (cause: Error) => void
    read = () => new Promise((_, fail) => { reject = fail })
    await show('visible')
    expect(button('Create schedule').disabled).toBe(true)
    await act(() => reject(new Error('unavailable')))
    expect(button('Create schedule').disabled).toBe(true)
    read = async () => ({ functions: [] })
    await act(() => button('Retry functions').click())
    expect(button('Create schedule').disabled).toBe(true)
    read = async () => catalog
    await act(() => button('Retry functions').click())
    expect(button('Create schedule').disabled).toBe(false)
    expect(button('{"demo":1}')).toBeDefined()
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('reads the functions for a new schedule only, and follows them while it is open', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  let functions: { function_id: string }[] | Promise<{ function_id: string }[]> = []
  const lists = vi.fn()
  const handlers = new Map<string, () => void>()
  const observed = new Map<string, string>()
  const host = {
    iii: {
      browserId: 'test',
      call: async (id: string) => {
        if (id !== 'engine::functions::list') return {}
        lists()
        return { functions: await functions }
      },
      on: (id: string, handler: () => void) => {
        handlers.set(`${id}::test`, handler)
        return () => handlers.delete(`${id}::test`)
      },
      observe: (source: string, target: string) => {
        observed.set(source, target)
        return () => observed.delete(source)
      },
    },
  } as unknown as Host
  const button = (label: string) => Array.from(node.querySelectorAll('button')).find((b) => b.textContent === label)!
  try {
    await act(() => root.render(<CronSchedulesPage host={host} />))
    expect(lists).not.toHaveBeenCalled()
    for (const label of ['New schedule', 'Task delivery', 'Choose target', '{}']) {
      await act(() => button(label).click())
    }
    expect(lists).toHaveBeenCalledTimes(1)
    expect(button('Create schedule').disabled).toBe(true)
    functions = [{ function_id: 'demo::run' }]
    await act(() => handlers.get(observed.get('engine::on-functions-changed')!)!())
    expect(lists).toHaveBeenCalledTimes(2)
    expect(button('Create schedule').disabled).toBe(false)
    // It goes again, and nobody can choose it while the list is on its way.
    let answer!: (functions: { function_id: string }[]) => void
    functions = new Promise((done) => { answer = done })
    await act(() => handlers.get(observed.get('engine::on-functions-changed')!)!())
    expect(button('Create schedule').disabled).toBe(true)
    await act(() => answer([]))
    expect(button('Create schedule').disabled).toBe(true)
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
  expect(observed.size).toBe(0)
})

it('releases the schedule it was asked for, and only that, when the page is left while it is sent', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  let answer!: (sent: unknown) => void
  const held = (function_call_id: string, turn_id: string, args: unknown) => ({
    function_call_id, turn_id, session_id: 's1', function_id: 'harness::observe', arguments_excerpt: args,
  })
  const call = vi.fn(async (id: string, _payload?: unknown): Promise<unknown> => {
    if (id === 'harness::send') return new Promise((done) => { answer = done })
    if (id === 'engine::functions::list') {
      return { functions: [{ function_id: 'approval::list-pending' }, { function_id: 'approval::resolve' }] }
    }
    if (id === 'approval::list-pending') return { pending: [
      held('asked', 't1', { function_id: 'cron::on-tick' }),
      held('another-turn', 't2', { function_id: 'cron::on-tick' }),
      held('with-a-target', 't1', { function_id: 'cron::on-tick', target: { function_id: 'shell::exec' } }),
    ] }
    if (id === 'harness::status') return { turn_id: 't1', status: 'running' }
    return {}
  })
  const selectConversation = vi.fn()
  const host = {
    chat: { composerModel: () => 'test', selectConversation },
    iii: { browserId: 'test', call, on: () => () => {}, observe: () => () => {} },
  } as unknown as Host
  const resolved = () => call.mock.calls.filter(([id]) => id === 'approval::resolve').map(([, payload]) => payload)
  try {
    await act(() => root.render(<CronSchedulesPage host={host} />))
    const idea = Array.from(node.querySelectorAll('button')).find((b) => b.textContent === 'Check the build hourly')!
    await act(() => idea.click())
    await act(() => {
      node.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    })
    expect(answer).toBeDefined()
    expect(resolved()).toEqual([])
    await act(() => root.render(null))
    await act(async () => answer({ session_id: 's1', turn_id: 't1' }))
    await vi.waitFor(() => expect(resolved()).toEqual([
      { session_id: 's1', function_call_id: 'asked', decision: 'allow' },
    ]))
    // The page is gone: it opens no chat behind somebody's back.
    expect(selectConversation).not.toHaveBeenCalled()
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
