// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from './page'
import Page from './page-body'
import { historyRow } from './src/page/useSecurityRunsLive'
import { useSecurityReconciliation } from './src/page/useSecurityReconciliation'

const mocks = vi.hoisted(() => ({ narrow: false, reconcile: vi.fn().mockRejectedValue(new Error('Unavailable')) }))
vi.mock('@iii-dev/console-ui/hooks', async (original) => ({
  ...(await original<typeof import('@iii-dev/console-ui/hooks')>()),
  useContainerNarrow: () => ({ ref: null, narrow: mocks.narrow }),
}))
vi.mock('./src/page/security-scan-data', async (original) => ({
  ...(await original<typeof import('./src/page/security-scan-data')>()),
  readReconciliation: mocks.reconcile,
}))

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    PageShell: box,
    PageBody: box,
    PageMain: box,
    PageSidebar: 'aside',
    PageHeader: ({ actions }: { actions: ReactNode }) => <div>{actions}</div>,
    Button: 'button',
    EmptyState: () => null,
    Eyebrow: box,
    LiveBadge: () => null,
    Input: ({ id, value, onChange }: { id: string; value: string; onChange: (value: string) => void }) => (
      <input id={id} value={value} readOnly onInput={(event) => onChange(event.currentTarget.value)} />
    ),
    SearchField: () => null,
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: ({ action }: { action: ReactNode }) => <div>{action}</div>,
    uiClasses: {},
  }
})

vi.mock('./src/page/SecurityRunDetail', () => ({
  SecurityRunDetail: ({ onBack }: { onBack: () => void }) => (
    <button type="button" onClick={onBack}>Back to history</button>
  ),
}))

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
  const request = Promise.withResolvers<unknown>()
  const list = vi.fn().mockResolvedValue({ runs: [run] })
  const host = {
    iii: {
      browserId: 'tab',
      on: () => () => {},
      addConnectionStateListener: () => () => {},
      observe,
      call: async (id: string) => {
        if (id === 'security-scan::list') return list()
        if (id === 'security-scan::request') return request.promise
        return {}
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
    const initial = sources()
    expect(initial).toEqual([
      'router::models::on-changed',
      'security-scan::on-action-changed',
      'security-scan::on-reconciliation-changed',
      'security-scan::on-run-changed',
      'session::on-created',
    ])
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

    const type = (field: HTMLInputElement, text: string) => {
      field.value = text
      field.dispatchEvent(new Event('input', { bubbles: true }))
    }
    act(() => {
      type(container.querySelector<HTMLInputElement>('#security-scan-new-repository')!, 'repo')
      type(input(), 'b'.repeat(40))
    })
    await act(async () => {
      input().form?.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    })
    expect(container.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true)
    await render('hidden')
    await render('visible')
    act(() => type(input(), 'c'.repeat(40)))
    await act(async () => request.resolve({ run_id: 'run', status: 'queued', deduplicated: false }))
    expect(input().value).toBe('c'.repeat(40))

    await act(async () => root.render(null))
    list.mockRejectedValueOnce({ code: 'TIMEOUT', message: 'No answer' })
    await render('visible')
    expect(stop().disabled).toBe(true)
    expect(container.querySelector('[data-run-id="run"]')?.hasAttribute('aria-current')).toBe(false)
    mocks.narrow = true
    await render('visible')
    act(() => container.querySelector<HTMLButtonElement>('[data-run-id="run"]')!.click())
    expect(container.querySelector('aside')?.style.display).toBe('none')
    await render('hidden')
    list.mockRejectedValueOnce({ code: 'invocation_failed', message: 'Refused' })
    await render('visible')
    expect(container.querySelector('[data-run-id="run"]')).toBeNull()
    expect(container.querySelector('aside')?.style.display).toBe('')
    act(() => type(input(), 'd'.repeat(40)))
    const retry = [...container.querySelectorAll('button')].find((button) => button.textContent === 'retry')!
    await act(async () => retry.click())
    expect(container.querySelector('aside')?.style.display).toBe('none')
    const back = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Back to history')!
    await act(async () => back.click())
    expect(container.querySelector('aside')?.style.display).toBe('')
    expect(input().value).toBe('d'.repeat(40))
  } finally {
    mocks.narrow = false
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('registers a resumable page', () => {
  const register = vi.fn()
  setup({
    pages: { register },
    components: {},
  } as unknown as Host)
  expect(register).toHaveBeenCalledWith(expect.objectContaining({ id: 'security-scan', resumable: true }))
})

it('keeps only history fields in a list row', () => {
  const row = {
    run_id: 'run',
    repository: 'repo',
    target_sha: 'a'.repeat(40),
    status: 'failed' as const,
    attempt: 1,
    finding_count: 0,
    created_at: 1,
    updated_at: 2,
  }
  expect(historyRow({ ...row, mode: 'scan', error: { code: 'failed', message: 'retry', retryable: true } })).toEqual(row)
})

it('uses the repository from this visit’s reconciliation', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const host = {} as Host
  function Sources() {
    const { data } = useSecurityReconciliation(host, 'run')
    return <span>{data?.github_repository}</span>
  }
  const show = (mode: 'hidden' | 'visible') =>
    act(async () => {
      root.render(<Activity mode={mode}><Sources /></Activity>)
    })
  try {
    mocks.reconcile.mockResolvedValueOnce({ run_id: 'run', sources: [], github_repository: 'org/repo' })
    await show('visible')
    expect(container.textContent).toBe('org/repo')
    await show('hidden')
    const next = Promise.withResolvers<unknown>()
    mocks.reconcile.mockReturnValueOnce(next.promise)
    await show('visible')
    expect(container.textContent).toBe('')
    await act(async () => next.reject(new Error('Unavailable')))
    expect(container.textContent).toBe('')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
