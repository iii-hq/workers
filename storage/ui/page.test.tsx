// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { StoragePage as Page } from './src/page'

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
    Breadcrumb: () => null,
    IconButton: 'button',
    Toolbar: ({ children, end }: { children: ReactNode; end?: ReactNode }) => (
      <div>{children}{end}</div>
    ),
    List: box,
    ListItem: ({ label, onClick }: { label: string; onClick: () => void }) => (
      <button type="button" onClick={onClick}>{label}</button>
    ),
    StatusBar: box,
    useConfirm: () => ({ dialog: null }),
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: () => null,
    uiClasses: {},
  }
})

it('keeps the folder and selection, gating transfers until the lists return', async () => {
  const handlers = new Set<{ id: string }>()
  const on = (id: string) => {
    const entry = { id }
    handlers.add(entry)
    return () => handlers.delete(entry)
  }
  const folder = { objects: [{ key: 'docs/note', size: 3, last_modified: '2026-01-01' }], common_prefixes: [] }
  const list = vi.fn().mockResolvedValue({ objects: [], common_prefixes: [], next_cursor: 'more' })
  const host = {
    iii: {
      browserId: 'tab',
      on,
      call: async (id: string, request: { prefix: string; cursor?: string }) => {
        if (id === 'storage::listBuckets') return { buckets: [{ name: 'photos', provider: 'local' }] }
        if (id === 'storage::listObjects') {
          if (request.cursor === 'more') return folder
          return request.prefix ? list() : { objects: [], common_prefixes: ['docs/'] }
        }
        return { content_type: 'text/plain', size: 3, last_modified: '2026-01-01', etag: 'a' }
      },
    },
  } as unknown as Host
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const render = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <Page host={host} />
        </Activity>,
      )
    })
  try {
    await render('visible')
    const button = (label: string) =>
      [...container.querySelectorAll('button')].find((item) => item.textContent?.trim() === label)!
    await act(async () => button('photos').click())
    await act(async () => button('docs').click())
    await act(async () => button('load more').click())
    await act(async () => button('note').click())
    expect(button('delete').disabled).toBe(false)
    expect(handlers.size).toBe(2)
    await render('hidden')
    expect(handlers.size).toBe(0)
    const next = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(next.promise)
    await render('visible')
    expect(handlers.size).toBe(2)
    expect(container.querySelector('h2')?.textContent).toBe('note')
    expect(button('note')).toBeTruthy()
    expect(button('upload').disabled).toBe(true)
    expect(button('delete').disabled).toBe(true)
    await act(async () => next.resolve({ objects: [], common_prefixes: [], next_cursor: 'more' }))
    expect(button('note')).toBeTruthy()
    expect(button('delete').disabled).toBe(false)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
