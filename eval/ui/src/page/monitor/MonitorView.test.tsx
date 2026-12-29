// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { EvalApi } from '../../api'
import { COST, LIMITS } from '../../fixtures'
import type { AnalysisDetailProps } from './detail/Detail'
import { MonitorView } from './MonitorView'
import type { SidebarProps } from './Sidebar'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Button: ({ onClick, children }: { onClick: () => void; children: ReactNode }) => (
      <button type="button" onClick={onClick}>
        {children}
      </button>
    ),
    EmptyState: box,
    LiveRegion: box,
    PageBody: box,
    PageMain: box,
    useConfirm: () => ({ confirm: vi.fn(), dialog: null }),
  }
})

const view = vi.hoisted(() => ({
  sidebar: vi.fn<(props: SidebarProps) => void>(),
  detail: vi.fn<(props: AnalysisDetailProps) => void>(),
}))

vi.mock('./Sidebar', () => ({
  Sidebar: (props: SidebarProps) => {
    view.sidebar(props)
    return <aside />
  },
}))
vi.mock('./detail/Detail', () => ({
  AnalysisDetail: (props: AnalysisDetailProps) => {
    view.detail(props)
    return <article>{props.evaluationId}</article>
  },
}))
vi.mock('./Settings', () => ({
  MonitorSettings: ({ canChange }: { canChange: boolean }) => <input aria-label="Draft" disabled={!canChange} />,
}))

const state = { config: null, observer_bound: true, cost: COST, limits: LIMITS }
const rows = ['a', 'b'].map((evaluation_id) => ({ evaluation_id, status: 'completed' }))
const cleanup: (() => void)[] = []

function mount(list: () => Promise<typeof rows>, monitor: (check: boolean) => Promise<unknown>) {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  cleanup.push(() => act(() => root.unmount()))
  let completed = () => {}
  const host = {
    iii: {
      on: (_id: string, callback: () => void) => {
        completed = callback
        return () => {}
      },
      observe: () => () => {},
    },
  } as unknown as Host
  const api = { list, monitor, reviews: async () => ({ reviews: [], summaries: [] }) } as unknown as EvalApi
  const show = (mode: 'hidden' | 'visible') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <MonitorView
            host={host}
            api={api}
            paneKey="test"
            panelSide="left"
            openRequest={null}
            onOpenHandled={() => {}}
          />
        </Activity>,
      )
    })
  return { container, show, complete: () => completed() }
}

afterEach(() => {
  for (const dispose of cleanup.splice(0)) dispose()
  window.localStorage.removeItem('eval:selection:test')
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('keeps B selected when the deletion of A finishes', async () => {
  const { show, container } = mount(async () => rows, async () => ({ ...state, config: { enabled: true } }))
  await show('visible')
  const sidebar = () => view.sidebar.mock.calls.at(-1)![0]
  await act(async () => sidebar().onSelect('a'))
  const deleted = view.detail.mock.calls.at(-1)![0].onDeleted
  await act(async () => sidebar().onSelect('b'))
  await act(async () => deleted('a'))
  expect(container.querySelector('article')?.textContent).toBe('b')
  expect(sidebar().records?.map((record) => record.evaluation_id)).toEqual(['b'])
})

it('retries history from narrow settings and keeps the draft mounted', async () => {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 320, 480))
  const list = vi.fn(async () => rows)
  const { show, container } = mount(list, async () => state)
  await show('visible')
  const input = container.querySelector('input')!
  input.value = 'draft'
  await show('hidden')
  list.mockRejectedValueOnce(Object.assign(new Error('Unavailable'), { code: 'TIMEOUT' }))
  await show('visible')
  expect(container.querySelector('aside')).toBeNull()
  expect(input.disabled).toBe(true)
  const retry = container.querySelector('button')!
  expect(retry.textContent).toBe('Retry')
  await act(async () => retry.click())
  expect(container.querySelector('input')).toBe(input)
  expect(input.value).toBe('draft')
  expect(input.disabled).toBe(false)
})

it('lets a slower configuration read finish across additional list reads', async () => {
  let finish!: (value: typeof state) => void
  const pending = new Promise<typeof state>((resolve) => {
    finish = resolve
  })
  const monitor = vi.fn(async (check: boolean) => (check ? state : pending))
  const list = vi.fn(async () => rows)
  const { show, complete, container } = mount(list, monitor)
  await show('visible')
  await act(async () => complete())
  expect(list).toHaveBeenCalledTimes(2)
  expect(monitor.mock.calls.filter(([check]) => !check)).toHaveLength(1)
  await act(async () => finish(state))
  expect(container.querySelector('input')?.disabled).toBe(false)
})
