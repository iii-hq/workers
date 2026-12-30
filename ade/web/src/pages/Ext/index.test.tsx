// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { EngineHost } from '@/components/engine/EngineHost'
import { engineUi } from '@/components/engine/engine-ui'
import { subscribeScreenOpen } from '@/lib/panel-context'
import { rememberPage } from '@/lib/remembered-pages'
import { registerExtPage, setWorkerPagesOff } from '@/lib/ui-slots'
import {
  extPageIdForScreen,
  parseWorkspaceTabs,
  type TabScreen,
} from '@/lib/workspace-tabs'
import { ExtPage } from '.'

const engine = vi.hoisted(() => ({
  state: 'connected',
  listeners: new Set<(state: string) => void>(),
  status: null as unknown,
  reads: 0,
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    addConnectionStateListener(listener: (state: string) => void) {
      engine.listeners.add(listener)
      listener(engine.state)
      return () => engine.listeners.delete(listener)
    },
    async call(id: string) {
      if (id !== 'compose::status' || !engine.status)
        throw new Error('function_not_found')
      engine.reads += 1
      return engine.status
    },
  }),
}))

const project = (states: string[]) => ({
  containers: states.map((state, i) => ({ container: `worker-${i}`, state })),
})

describe('ExtPage while its worker is away', () => {
  const cleanups: Array<() => void> = []

  beforeEach(() => {
    vi.useFakeTimers()
    engine.state = 'connected'
    engine.status = null
    engine.reads = 0
  })
  afterEach(() => {
    for (const cleanup of cleanups.splice(0)) cleanup()
    vi.useRealTimers()
    localStorage.clear()
  })

  const pass = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

  async function open(pageId = 'control-plane') {
    const container = document.createElement('div')
    const root = createRoot(container)
    cleanups.push(() => act(() => root.unmount()))
    await act(async () =>
      root.render(<ExtPage pageId={pageId} onRequestClose={vi.fn()} />),
    )
    return container
  }
  const register = () =>
    act(() => {
      cleanups.unshift(
        registerExtPage({
          id: 'control-plane',
          title: 'Control plane',
          scope: 'control-plane',
          path: 'control-plane/page.js',
          render: () => <div>Registered control plane</div>,
        }),
      )
    })
  const steps = (el: HTMLElement) =>
    [...el.querySelectorAll('.nui-hstep')].map((s) => [
      s.getAttribute('data-state'),
      s.querySelector('.nui-hstep-detail')?.textContent ?? null,
    ])

  it.each(['tower', 'ext:tower'])(
    'restores a stored %s tab, waits without an error, and renders it when its worker registers',
    async (legacyScreen) => {
      const [restored] = parseWorkspaceTabs({
        tabs: [{ id: 'restored', screens: [legacyScreen as TabScreen] }],
      })
      const pageId = extPageIdForScreen(restored.screens[0] as TabScreen)
      expect(pageId).toBe('control-plane')
      const el = await open(pageId ?? '')
      expect(el.innerHTML).toContain('aria-label="close panel"')
      // A script that is still loading comes back sooner than the steps.
      expect(el.textContent).not.toContain('Starting')
      await pass(1_000)
      expect(el.querySelector('h2')?.textContent).toBe('Starting')

      await register()
      expect(el.textContent).toContain('Registered control plane')
      expect(el.textContent).not.toContain('Starting')
    },
  )

  it('waits for the engine, then counts the workers that are ready', async () => {
    engine.state = 'reconnecting'
    engine.status = project([
      'ready',
      'ready',
      'ready',
      ...Array(4).fill('starting'),
    ])
    const el = await open()
    await pass(1_000)
    expect(steps(el)).toEqual([
      ['active', null],
      ['pending', null],
      ['pending', null],
    ])
    expect(engine.reads).toBe(0)

    await act(async () => {
      for (const listener of engine.listeners) listener('connected')
    })
    expect(steps(el)[1]).toEqual(['active', '3 of 7'])
    engine.status = project([...Array(6).fill('ready'), 'starting'])
    await pass(2_000)
    expect(steps(el)[1]).toEqual(['active', '6 of 7'])
  })

  it('names the worker that did not start, and leads to Workers', async () => {
    const opened = vi.fn()
    cleanups.push(subscribeScreenOpen(opened))
    engine.status = project(['ready', 'failed', 'starting'])
    const el = await open()
    await pass(1_000)
    expect(steps(el)[1]).toEqual(['active', '1 of 3'])
    expect(el.textContent).toContain("worker-1 didn't start")
    const button = [...el.querySelectorAll('button')].find((b) =>
      b.textContent?.includes('Open Workers'),
    )
    act(() => button?.click())
    expect(opened).toHaveBeenCalledWith({ screen: 'workers' })
  })

  it('says what to do when every worker is ready and the page is still missing', async () => {
    engine.status = project(['ready'])
    const el = await open()
    await pass(1_000)
    expect(el.textContent).toContain('Every worker is ready')
  })

  it('has no number without compose', async () => {
    const el = await open()
    await pass(1_000)
    expect(steps(el)[1]).toEqual(['active', 'Waiting for control-plane'])
  })

  it('shows the last rows at once, greyed, with their time and the machine', async () => {
    rememberPage('control-plane', {
      title: 'Machine name',
      at: new Date(2020, 0, 2, 14, 2).getTime(),
      rows: [
        { name: 'Alex', state: 'waits', detail: 'Waits for you' },
        { name: 'Release', state: 'stuck', detail: 'Failed' },
      ],
    })
    const el = await open()
    expect(el.textContent).toContain('As of Jan 2, 14:02')
    expect(
      [...el.querySelectorAll('[aria-label="Last known"] li')].map(
        (li) => li.textContent,
      ),
    ).toEqual(['AlexWaits for you', 'ReleaseFailed'])
    await pass(1_000)
    expect(el.querySelector('h2')?.textContent).toBe('Starting Machine name')
  })

  it('stops reading once the page is here', async () => {
    engine.status = project(['ready', 'starting'])
    await open()
    await pass(1_000)
    await register()
    const before = engine.reads
    await pass(10_000)
    expect(engine.reads).toBe(before)
  })

  it('says when worker pages are off on this engine, and opens Engines', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('{}')),
    )
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    cleanups.push(() => {
      act(() => {
        root.unmount()
        engineUi.reset()
        setWorkerPagesOff(false)
      })
      container.remove()
      vi.unstubAllGlobals()
    })
    setWorkerPagesOff(true)
    await act(async () =>
      root.render(
        <>
          <ExtPage pageId="ide" />
          <EngineHost />
        </>,
      ),
    )
    expect(container.textContent).toContain(
      'Worker pages are off on this engine',
    )
    expect(container.textContent).toContain('Trust this engine')
    expect(container.textContent).not.toContain('Waiting for worker')

    const open = [...container.querySelectorAll('button')].find(
      (b) => b.textContent === 'Open Engines',
    )
    await act(async () => open?.click())
    expect(document.querySelector('[data-engines-dialog]')).not.toBeNull()
  })
})
