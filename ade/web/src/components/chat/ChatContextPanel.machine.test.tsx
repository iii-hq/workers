// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  resetFoldedGroups,
  setSectionHidden,
  toggleGroup,
} from '@/lib/context-groups'
import type { Conversation } from '@/types/chat'

const engine = vi.hoisted(() => ({
  calls: [] as string[],
  fail: false,
  volumes: [] as { mount: string; used: number; available: number }[],
  observed: [] as { fn: string; target: string }[],
  handlers: new Map<string, (payload: unknown) => void>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string) => {
      engine.calls.push(id)
      if (id !== 'system::snapshot') return { items: [] }
      if (engine.fail) throw new Error('away')
      return {
        cpu: { usage: 34, threads: 16 },
        memory: { total: 64e9, used: 48e9 },
        volumes: engine.volumes,
      }
    },
    on: (id: string, handler: (payload: unknown) => void) => {
      engine.handlers.set(id, handler)
      return () => engine.handlers.delete(id)
    },
    observe: ({ function_id: fn }: { function_id: string }, target: string) => {
      const entry = { fn, target }
      engine.observed.push(entry)
      return () => engine.observed.splice(engine.observed.indexOf(entry), 1)
    },
  }),
}))

import { ChatContextPanel } from './ChatContextPanel'

let root: Root
let view: HTMLElement
const settle = () =>
  act(async () => {
    for (let i = 0; i < 4; i += 1)
      await new Promise((resolve) => setTimeout(resolve, 0))
  })
async function render({ active = true, machineLoad = true } = {}) {
  const conversation: Conversation = {
    id: 'main',
    title: 'main',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
  }
  await act(async () => {
    setChatCapabilitiesForTests({ machineLoad })
    root.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={conversation}
          conversations={[conversation]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={() => {}}
          onOpenConversation={() => {}}
          shellAvailable={false}
          githubAvailable={false}
          active={active}
        />
      </TooltipProvider>,
    )
  })
  await settle()
}
const text = () => machine()?.textContent ?? ''
const machine = () => view.querySelector('section[aria-label="Machine"]')
const follows = () =>
  engine.observed.some(({ fn }) => fn === 'system::on-sample')
const sample = (values: Record<string, number>) => {
  const target = engine.observed.find(
    ({ fn }) => fn === 'system::on-sample',
  )?.target
  return act(async () =>
    engine.handlers.get(target?.replace(/::tab$/, '') ?? '')?.({
      at: 1,
      values,
    }),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  resetFoldedGroups()
  engine.calls = []
  engine.fail = false
  engine.volumes = [
    { mount: '/', used: 700e9, available: 200e9 },
    { mount: '/data', used: 1e12, available: 1e12 },
  ]
  engine.observed.length = 0
  engine.handlers.clear()
  view = document.body.appendChild(document.createElement('div'))
  root = createRoot(view)
})
afterEach(() => {
  act(() => root.unmount())
  view.remove()
  setChatCapabilitiesForTests(null)
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('Machine in the side panel', () => {
  it('asks nothing until somebody ticks it', async () => {
    await render()
    expect(machine()).toBeNull()
    expect(engine.calls).not.toContain('system::snapshot')
    expect(follows()).toBe(false)
  })

  it('shows processor, memory and disk, and the other volumes on request', async () => {
    setSectionHidden('machine', false)
    await render()
    expect(text()).toContain('Processor34%')
    expect(text()).toContain('Memory48 GB of 64 GB')
    expect(text()).toContain('Disk200 GB left')
    expect(text()).not.toContain('/data')
    // Its figures are no buttons: only the header's fold and the last row are.
    const more = [...(machine()?.querySelectorAll('button') ?? [])].at(-1)
    act(() => more?.click())
    expect(text()).toContain('1.0 TB left')
    expect(text()).toContain('Show less')
  })

  it('shows another disk by itself once it is nearly full, folded too', async () => {
    engine.volumes[1].available = 1e9
    setSectionHidden('machine', false)
    await render()
    expect(text()).toContain('1.0 GB left')
    act(() => toggleGroup('machine'))
    expect(text()).toContain('/data · 1.0 GB left')
  })

  it('reads again after a failed read, and what came or went since', async () => {
    engine.fail = true
    setSectionHidden('machine', false)
    await render()
    expect(text()).toContain('Not read yet')
    engine.fail = false
    const now = Date.now()
    const clock = vi.spyOn(Date, 'now').mockReturnValue(now + 7_000)
    await sample({ cpu: 1 })
    await settle()
    expect(text()).toContain('Disk200 GB left')
    engine.volumes = [{ mount: '/', used: 899.1e9, available: 0.9e9 }]
    clock.mockReturnValue(now + 40_000)
    await sample({ cpu: 1, 'space:/': 99.9 })
    await settle()
    expect(text()).toContain('Disk900 MB left')
  })

  it('takes a sample every few seconds, not every one', async () => {
    setSectionHidden('machine', false)
    await render()
    await sample({ cpu: 90 })
    expect(text()).toContain('Processor34%')
    const now = Date.now()
    vi.spyOn(Date, 'now').mockReturnValue(now + 4_000)
    await sample({ cpu: 91 })
    expect(text()).toContain('Processor91%')
  })

  it('stops following when the panel closes or the worker is gone', async () => {
    setSectionHidden('machine', false)
    await render()
    expect(follows()).toBe(true)
    await render({ active: false })
    expect(follows()).toBe(false)
    // Old figures are gone, the section's place is kept.
    expect(text()).toContain('Not read yet')
    await render()
    expect(follows()).toBe(true)
    await render({ machineLoad: false })
    expect(follows()).toBe(false)
    expect(machine()).toBeNull()
  })
})
