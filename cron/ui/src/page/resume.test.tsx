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
    PageShell: Box, PageHeader: Box, PageBody: Box, PageMain: Box, EmptyState: Box, Skeleton: Box, StatusPanel: Box,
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
  const sessions = { sessions: [{ session_id: 'chat' }] }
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
    await show('hidden')
    expect(observers).toBe(0)
    let finish!: (value: typeof sessions) => void
    read = () => new Promise((resolve) => { finish = resolve })
    await show('visible')
    expect(node.querySelector('textarea')!.value).toBe(draft)
    expect(node.textContent).toContain('Daily report')
    expect(button('Remove').disabled).toBe(true)
    expect(observers).toBe(2)
    await act(() => finish(sessions))
    expect(button('Remove').disabled).toBe(false)
  } finally {
    await act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
