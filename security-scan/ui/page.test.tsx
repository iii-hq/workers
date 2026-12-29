// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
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
    Input: ({ id, value, onChange }: { id: string; value: string; onChange: (value: string) => void }) => (
      <input id={id} value={value} onInput={(event) => onChange(event.currentTarget.value)} />
    ),
    SearchField: () => null,
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: () => null,
    uiClasses: {},
  }
})

vi.mock('./src/page/SecurityRunDetail', () => ({ SecurityRunDetail: () => null }))

it('keeps the scan draft and waits for current runs before allowing stop on return', async () => {
  const subscriptions = new Set<{ source: string }>()
  const observe = (source: string) => {
    const entry = { source }
    subscriptions.add(entry)
    return () => subscriptions.delete(entry)
  }
  const sources = () => [...subscriptions].map(({ source }) => source).sort()
  const run = {
    run_id: 'run',
    repository: 'repo',
    target_sha: 'a'.repeat(40),
    status: 'analyzing',
    mode: 'scan',
    attempt: 1,
    finding_count: 0,
    created_at: 1,
    updated_at: 2,
  }
  const list = vi.fn().mockResolvedValue({ runs: [run] })
  const host = {
    iii: {
      browserId: 'tab',
      on: () => () => {},
      addConnectionStateListener: () => () => {},
      observe,
      call: async (id: string) => (id === 'security-scan::list' ? list() : {}),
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
    const initial = sources()
    expect(initial).toContain('security-scan::on-run-changed')
    const input = () => container.querySelector<HTMLInputElement>('#security-scan-new-sha')!
    const stop = () => container.querySelector<HTMLButtonElement>('[aria-label="Stop repo scan"]')!
    expect(stop().disabled).toBe(false)
    act(() => {
      input().value = 'abc'
      input().dispatchEvent(new Event('input', { bubbles: true }))
    })
    await render('hidden')
    expect(sources()).toEqual([])
    const next = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(next.promise)
    await render('visible')
    expect(sources()).toEqual(initial)
    expect(input().value).toBe('abc')
    expect(stop().disabled).toBe(true)
    await act(async () => next.resolve({ runs: [run] }))
    expect(stop().disabled).toBe(false)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
