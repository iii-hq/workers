// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from './page'
import Page from './page-body'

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
    IconButton: 'button',
    LiveRegion: () => null,
    Checkbox: ({ indeterminate: _mixed, ...props }: { checked: boolean; onChange: () => void; indeterminate?: boolean }) => (
      <input type="checkbox" {...props} />
    ),
    SegmentedControl: () => null,
    SearchField: () => null,
    Table: box,
    TableViewport: box,
    TableFrame: box,
    TableHead: box,
    TableHeader: box,
    TableRow: box,
    TableBody: box,
    TableCell: box,
    Badge: box,
    Chip: box,
    StatusBar: box,
    DropdownMenu: box,
    DropdownMenuItem: box,
    DropdownMenuTrigger: box,
    DropdownMenuContent: () => null,
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: () => null,
    uiClasses: {},
  }
})

vi.mock('./src/settings/SentinelConfigForm', () => ({ SentinelConfigForm: () => null }))
vi.mock('./src/page/detail', () => ({ GroupDetailView: () => null }))

it('keeps selection and scroll but waits for fresh groups before resolving', async () => {
  const subscriptions = new Set<{ source: string }>()
  const observe = (source: string) => {
    const entry = { source }
    subscriptions.add(entry)
    return () => subscriptions.delete(entry)
  }
  const sources = () => [...subscriptions].map(({ source }) => source).sort()
  const group = {
    id: 'a',
    title: 'Timeout',
    status: 'new',
    service_name: 'worker',
    first_seen_ms: 1,
    last_seen_ms: 2,
    occurrence_count: 2,
    sessions_affected: 0,
    sparkline: [1, 1],
  }
  const data = { groups: [group], total: 1, relevant_total: 1, noise_total: 0 }
  const list = vi.fn().mockResolvedValue(data)
  const host = {
    iii: {
      browserId: 'tab',
      on: () => () => {},
      observe,
      call: async (id: string, request: unknown) => (id === 'sentinel::groups::list' ? list(request) : null),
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
    const initial = sources()
    expect(initial).toEqual(['sentinel::on-group-changed', 'sentinel::on-investigation-changed'])
    const pick = () => container.querySelector<HTMLInputElement>('[aria-label="Select Timeout"]')!
    const resolve = () => [...container.querySelectorAll('button')].find((button) => button.textContent === 'Resolve')!
    act(() => pick().click())
    const scroll = container.querySelector<HTMLElement>('.sentinel-ui-scroll')!
    scroll.scrollTop = 125
    expect(resolve().disabled).toBe(false)
    await render('hidden')
    expect(sources()).toEqual([])
    const next = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(next.promise)
    await render('visible')
    expect(sources()).toEqual(initial)
    const visibleScroll = container.querySelector<HTMLElement>('.sentinel-ui-scroll')
    expect(visibleScroll).toBe(scroll)
    expect(visibleScroll?.scrollTop).toBe(125)
    expect(pick().checked).toBe(true)
    expect(resolve().disabled).toBe(true)
    await act(async () => next.resolve(data))
    expect(resolve().disabled).toBe(false)

    await act(async () => root.render(null))
    const reopened = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(reopened.promise)
    await render('visible')
    expect(pick()).toBeNull()
    await act(async () => reopened.resolve({ ...data, total: 2 }))
    const more = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Show 1 more')!
    await act(async () => more.click())
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ limit: 100 }))
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('registers a resumable page', () => {
  const register = vi.fn()
  setup({
    pages: { register },
    components: {},
    configForms: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
  } as unknown as Host)
  expect(register).toHaveBeenCalledWith(expect.objectContaining({ id: 'sentinel', resumable: true }))
})
