// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { COST, LIMITS } from '../fixtures'
import { EvalPage } from './index'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Button: ({ type, disabled, children }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type={type ?? 'button'} disabled={disabled}>
        {children}
      </button>
    ),
    EmptyState: box,
    IconButton: box,
    Input: ({ value, onChange }: { value: string; onChange: (value: string) => void }) => (
      <input value={value} onChange={(event) => onChange(event.target.value)} />
    ),
    List: box,
    ListItem: box,
    LiveRegion: box,
    PageBody: box,
    PageHeader: box,
    PageMain: box,
    PageShell: box,
    PageSidebar: box,
    SegmentedControl: box,
    Skeleton: box,
    StatusDot: box,
    StatusPanel: box,
    useConfirm: () => ({ confirm: vi.fn(), dialog: null }),
  }
})

it('keeps the session draft and waits for fresh history before allowing analysis', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const history = {
    evaluations: [
      {
        evaluation_id: 'eval-1',
        session_id: 'session-1',
        source_title: 'Earlier analysis',
        created_at: 1000,
        updated_at: 1000,
        status: 'completed',
        counters: { suggestions: 0, diagnostics: 0 },
        usage: {},
      },
    ],
  }
  let read = Promise.resolve(history)
  let observers = 0
  const handlers = new Set<() => void>()
  const call = vi.fn(async (id: string) => {
    if (id === 'eval::list') return read
    if (id === 'eval::reviews') return { reviews: [], summaries: [] }
    if (id === 'eval::config') {
      return {
        config: { enabled: true, model: { model: 'm', provider: 'p' } },
        observer_bound: true,
        cost: COST,
        limits: LIMITS,
      }
    }
    throw new Error(id)
  })
  const host = {
    iii: {
      call,
      on: (_id: string, handler: () => void) => {
        handlers.add(handler)
        return () => handlers.delete(handler)
      },
      observe: () => {
        observers++
        return () => observers--
      },
    },
  } as unknown as Host
  const show = (mode: 'hidden' | 'visible') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <EvalPage host={host} />
        </Activity>,
      )
    })
  const submit = () => container.querySelector<HTMLButtonElement>('button[type="submit"]')!
  try {
    await show('visible')
    expect(submit().disabled).toBe(false)
    const input = container.querySelector('input')!
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, 'in progress')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await show('hidden')
    expect([handlers.size, observers]).toEqual([0, 0])
    let finish!: (value: typeof history) => void
    read = new Promise((resolve) => {
      finish = resolve
    })
    await show('visible')
    expect([handlers.size, observers]).toEqual([1, 1])
    expect(container.querySelector('input')?.value).toBe('in progress')
    expect(container.textContent).toContain('Earlier analysis')
    expect(container.textContent).toContain('Updating…')
    expect(submit().disabled).toBe(true)
    await act(async () => finish({ evaluations: [] }))
    expect(container.textContent).not.toContain('Earlier analysis')
    expect(submit().disabled).toBe(false)
    read = Promise.resolve(history)
    await act(async () => {
      for (const handler of handlers) handler()
    })
    expect(container.textContent).toContain('Earlier analysis')
    await act(async () => root.render(null))
    read = new Promise(() => {})
    await show('visible')
    expect(container.textContent).not.toContain('Earlier analysis')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
