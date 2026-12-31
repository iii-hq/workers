// @vitest-environment jsdom

import type { ContextSectionSummary, Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MachineSection, registerMachineSection } from '../src/machine-section'

const engine = {
  calls: [] as string[],
  fail: false,
  volumes: [] as { mount: string; used: number; available: number; level?: string }[],
  memory: { total: 64e9, used: 48e9 },
  /** The targets that observe `system::on-sample`. */
  targets: [] as string[],
  handlers: new Map<string, (payload: unknown) => void>(),
}
const iii = {
  browserId: 'tab',
  call: async (id: string) => {
    engine.calls.push(id)
    if (engine.fail) throw new Error('away')
    return {
      cpu: { usage: 34, threads: 16 },
      memory: engine.memory,
      volumes: engine.volumes,
    }
  },
  on: (id: string, handler: (payload: unknown) => void) => {
    engine.handlers.set(`${id}::tab`, handler)
    return () => engine.handlers.delete(`${id}::tab`)
  },
  observe: (source: string, target: string) => {
    expect(source).toBe('system::on-sample')
    engine.targets.push(target)
    return () => engine.targets.splice(engine.targets.indexOf(target), 1)
  },
} as unknown as Host['iii']

let root: Root
let view: HTMLElement
let summary: ContextSectionSummary
const setSummary = (next: ContextSectionSummary) => {
  summary = next
}
const settle = () =>
  act(async () => {
    for (let i = 0; i < 5; i += 1) await Promise.resolve()
  })
async function render({ active = true, panels = 1 } = {}) {
  act(() =>
    root.render(
      Array.from({ length: panels }, (_, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: two panels that never move
        <MachineSection key={index} iii={iii} active={active} setSummary={setSummary} />
      )),
    ),
  )
  await settle()
}
const text = () => view.textContent ?? ''
const sample = (
  values: Record<string, number>,
  rest: { volumes?: typeof engine.volumes; interval_ms?: number } = {},
) =>
  act(async () => {
    for (const target of engine.targets) engine.handlers.get(target)?.({ at: 1, values, ...rest })
  })
const setTab = (state: 'visible' | 'hidden') =>
  act(async () => {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state)
    document.dispatchEvent(new Event('visibilitychange'))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  engine.calls = []
  engine.fail = false
  engine.memory = { total: 64e9, used: 48e9 }
  engine.volumes = [
    { mount: '/', used: 700e9, available: 200e9 },
    { mount: '/data', used: 1e12, available: 1e12 },
  ]
  engine.targets.length = 0
  engine.handlers.clear()
  summary = {}
  view = document.body.appendChild(document.createElement('div'))
  root = createRoot(view)
})
afterEach(() => {
  act(() => root.unmount())
  view.remove()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('Machine in the side panel', () => {
  it('registers off at first, where the console has the slot', () => {
    const registerContextSection = vi.fn(() => () => {})
    registerMachineSection({ iii, chat: { registerContextSection } } as unknown as Host)
    expect(registerContextSection).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'system-machine', title: 'Machine', offAtFirst: true }),
    )
    expect(registerMachineSection({ iii, chat: {} } as unknown as Host)).toBeUndefined()
    expect(registerMachineSection({ iii } as unknown as Host)).toBeUndefined()
  })

  it('shows processor, memory and disk, and the other volumes on request', async () => {
    await render()
    expect(text()).toContain('Processor34%')
    expect(text()).toContain('Memory48 GB of 64 GB')
    expect(text()).toContain('Disk200 GB left')
    expect(text()).not.toContain('/data')
    expect(summary).toEqual({ brief: 'Processor 34% · Memory 75% · Disk 78%' })
    act(() => view.querySelector('button')?.click())
    expect(text()).toContain('/data1.0 TB left')
    expect(text()).toContain('Show less')
  })

  it('shows another disk by itself once it is nearly full, in the header too', async () => {
    engine.volumes[1] = { mount: '/data', used: 1.8e12, available: 0.2e12, level: 'warning' }
    await render()
    expect(text()).toContain('/data200 GB left')
    expect(view.querySelector('button')).toBeNull()
    expect(view.querySelectorAll('[data-level="warning"]')).toHaveLength(1)
    expect(summary).toEqual({ brief: '/data · 200 GB left', tone: 'warn' })
  })

  it('names the disk in the header that is worst off', async () => {
    engine.volumes[0].level = 'warning'
    engine.volumes[1] = { mount: '/data', used: 1.999e12, available: 1e9, level: 'critical' }
    await render()
    expect(summary).toEqual({ brief: '/data · 1.0 GB left', tone: 'alert' })
  })

  it('has the disks from the samples, and reads the worker once', async () => {
    vi.useFakeTimers()
    const later = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
    await render()
    expect(text()).toContain('Disk200 GB left')
    for (let i = 0; i < 20; i += 1) {
      await later(5_000)
      await sample({ cpu: 34 }, { volumes: [{ mount: '/', used: 899.1e9, available: 0.9e9 }] })
    }
    expect(text()).toContain('Disk900 MB left')
    expect(text()).not.toContain('Show 1 more')
    expect(engine.calls).toEqual(['system::snapshot'])
  })

  it('asks again with a sample after a read that failed', async () => {
    vi.useFakeTimers()
    const later = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
    engine.fail = true
    await render()
    expect(text()).toBe('No figures right now')
    engine.fail = false
    await sample({ cpu: 34 })
    expect(engine.calls).toHaveLength(1)
    await later(3_000)
    await sample({ cpu: 34 })
    await settle()
    expect(engine.calls).toHaveLength(2)
    expect(text()).toContain('Disk200 GB left')
  })

  it('shows no old figures once the samples stop, and asks nobody', async () => {
    vi.useFakeTimers()
    const later = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
    await render()
    await later(29_000)
    expect(text()).toContain('Processor34%')
    await later(2_000)
    expect(text()).toBe('No figures right now')
    expect(summary).toEqual({})
    expect(engine.calls).toHaveLength(1)
    await sample({ cpu: 34 })
    await settle()
    expect(text()).toContain('Processor34%')
  })

  it('keeps its figures between samples that are a minute apart', async () => {
    vi.useFakeTimers()
    const later = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
    await render()
    // A new observer gets the latest sample at once.
    await sample({ cpu: 34 }, { interval_ms: 60_000 })
    await later(59_000)
    expect(text()).toContain('Processor34%')
    await later(1_000)
    await sample({ cpu: 35 }, { interval_ms: 60_000 })
    await later(119_000)
    expect(text()).toContain('Processor35%')
    await later(2_000)
    expect(text()).toBe('No figures right now')
  })

  it('asks for the memory again once a sample could read it', async () => {
    vi.useFakeTimers()
    const later = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
    engine.memory = { total: 0, used: 0 }
    await render()
    expect(text()).not.toContain('Memory')
    engine.memory = { total: 64e9, used: 48e9 }
    await later(4_000)
    await sample({ cpu: 34 })
    expect(engine.calls).toHaveLength(1)
    // A read that fails takes nothing away.
    engine.fail = true
    await later(4_000)
    await sample({ cpu: 34, ram: 75 })
    await settle()
    expect(engine.calls).toHaveLength(2)
    expect(text()).toContain('Processor34%')
    engine.fail = false
    await later(4_000)
    await sample({ cpu: 34, ram: 75 })
    await settle()
    expect(engine.calls).toHaveLength(3)
    expect(text()).toContain('Memory48 GB of 64 GB')
  })

  it('takes a sample every few seconds, not every one', async () => {
    await render()
    await sample({ cpu: 90 })
    expect(text()).toContain('Processor34%')
    const now = Date.now()
    vi.spyOn(Date, 'now').mockReturnValue(now + 4_000)
    await sample({ cpu: 91 })
    expect(text()).toContain('Processor91%')
  })

  it('stops following when the panel closes or its tab goes to the back', async () => {
    await render()
    expect(engine.targets).toHaveLength(1)
    await render({ active: false })
    expect(engine.targets).toHaveLength(0)
    expect(engine.handlers.size).toBe(0)
    // Old figures are gone, the section's place is kept.
    expect(text()).toBe('No figures right now')
    await render()
    expect(engine.targets).toHaveLength(1)
    await setTab('hidden')
    expect(engine.targets).toHaveLength(0)
    await setTab('visible')
    await settle()
    expect(text()).toContain('Processor34%')
  })

  it('follows once per panel, so closing one leaves the other its figures', async () => {
    await render({ panels: 2 })
    expect(new Set(engine.targets).size).toBe(2)
    await render({ panels: 1 })
    const now = Date.now()
    vi.spyOn(Date, 'now').mockReturnValue(now + 4_000)
    await sample({ cpu: 91 })
    expect(text()).toContain('Processor91%')
  })
})
