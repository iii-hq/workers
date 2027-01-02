// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { GithubPage } from './GithubPage'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Badge: box,
    Button: ({ children, onClick, 'aria-pressed': pressed }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type="button" onClick={onClick} aria-pressed={pressed}>
        {children}
      </button>
    ),
    ErrorBoundary: box,
    PageHeader: box,
    PageShell: box,
    SegmentedControl: () => null,
    Skeleton: box,
    StatusDot: box,
    Toolbar: ({ children, end }: { children: ReactNode; end: ReactNode }) => (
      <>
        {children}
        {end}
      </>
    ),
  }
})

it('keeps the selected commit, rechecks the graph and observes once on return', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  let observers = 0
  const handlers = new Set<() => void>()
  const connections = new Set<(state: string) => void>()
  const log = { exit_code: 0, stdout: ['123abc', '', 'main', 'Jo', '0', 'First'].join('\u001f') }
  let pending: Promise<typeof log> | undefined
  const call = vi.fn(async (_id: string, request: { args: string[] }) =>
    request.args.includes('log') && pending ? pending : log,
  )
  const host = {
    iii: {
      call,
      addConnectionStateListener: (handler: (state: string) => void) => {
        connections.add(handler)
        return () => connections.delete(handler)
      },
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
          <GithubPage host={host} />
        </Activity>,
      )
    })
  try {
    await show('visible')
    await act(async () => container.querySelector<HTMLElement>('.gh-ui-graph-row')?.click())
    await show('hidden')
    expect([handlers.size, observers]).toEqual([0, 0])
    let finish!: (answer: typeof log) => void
    pending = new Promise((resolve) => {
      finish = resolve
    })
    await show('visible')
    expect([handlers.size, observers]).toEqual([1, 1])
    expect(call.mock.calls.filter(([, request]) => request.args.includes('log'))).toHaveLength(2)
    expect(container.textContent).toContain('Updating…')
    expect(container.querySelector('.gh-ui-graph-row')?.getAttribute('aria-pressed')).toBe('true')
    await act(async () => finish({ ...log, stdout: log.stdout.replace('First', 'Second') }))
    expect(container.textContent).toContain('Second')
    expect(container.textContent).not.toContain('Updating…')
    const toggle = container.querySelector<HTMLButtonElement>('button[aria-pressed]')!
    act(() => toggle.click())
    const reads = call.mock.calls.length
    await act(async () => {
      for (const handler of handlers) handler()
    })
    await act(async () => {
      for (const handler of connections) {
        handler('connected')
        handler('disconnected')
        handler('connected')
      }
    })
    expect(call.mock.calls).toHaveLength(reads)
    await act(async () => container.querySelectorAll('button')[1].click())
    expect(call.mock.calls).toHaveLength(reads + 1)
    act(() => toggle.click())
    await act(async () => {
      for (const handler of handlers) handler()
    })
    expect(call.mock.calls).toHaveLength(reads + 2)
    await act(async () => root.render(null))
    pending = new Promise(() => {})
    await show('visible')
    expect(container.querySelector('.gh-ui-graph-row')).toBeNull()
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
