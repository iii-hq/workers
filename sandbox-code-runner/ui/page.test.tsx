// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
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
    CodeEditor: () => null,
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: () => null,
    uiClasses: {},
  }
})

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
