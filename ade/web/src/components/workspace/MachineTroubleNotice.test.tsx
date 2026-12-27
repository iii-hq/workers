// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Trouble } from '@/lib/machine-trouble'

const engine = vi.hoisted(() => ({
  present: true,
  say: (_event: unknown) => {},
  /** What `system::trouble` answers; rejects like an older worker without it. */
  asked: undefined as unknown,
  dispose: vi.fn(),
  openConversation: vi.fn(),
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    id: string,
    _selection: unknown,
    onEvent: (event: unknown) => void,
  ) => {
    expect(id).toBe('system::on-trouble')
    engine.say = onEvent
    return engine.dispose
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string) => {
      expect(id).toBe('system::trouble')
      if (engine.asked === undefined) throw new Error('function not found')
      return engine.asked
    },
  }),
}))
vi.mock('@/hooks/use-worker-presence', () => ({
  useWorkerPresence: () => ({ present: engine.present, loading: false }),
  isWorkerPresent: (status: { present: boolean }) => status.present,
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: () => ({
    conversations: [{ id: 's_1', title: 'Build the shop' }],
    openConversation: engine.openConversation,
  }),
}))

import { MachineTroubleNotice } from './MachineTroubleNotice'

const memory = (since: number): Trouble => ({
  kind: 'memory',
  since,
  available: 512_000_000,
  total: 34_000_000_000,
  users: [
    {
      kind: 'chat',
      name: '',
      session_id: 's_1',
      processes: 9,
      cpu: 210,
      mem: 12_000_000_000,
    },
    { kind: 'process', name: 'rustc', processes: 14, cpu: 900, mem: 9e9 },
  ],
})

let container: HTMLDivElement
let root: Root
const render = () =>
  act(async () => root.render(<MachineTroubleNotice enabled />))
let at = 1
const say = (...troubles: Trouble[]) =>
  act(async () => engine.say({ at: at++, troubles }))
const button = (name: string | RegExp) =>
  [...document.querySelectorAll('button')].find((item) => {
    const label = item.getAttribute('aria-label') ?? item.textContent ?? ''
    return typeof name === 'string' ? label === name : name.test(label)
  })
const press = async (name: string | RegExp) => {
  const target = button(name)
  if (!target) throw new Error(`no button ${name}`)
  await act(async () => target.click())
}
const LOW = 'The machine is low on memory'

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  engine.present = true
  engine.asked = undefined
  at = 1
  engine.openConversation.mockClear()
  engine.dispose.mockClear()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await render()
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('MachineTroubleNotice', () => {
  it('shows nothing while all is well, and goes when the trouble is over', async () => {
    await say()
    expect(container.querySelector('button')).toBeNull()
    expect(container.textContent).toBe('')
    await say(memory(1))
    expect(button(LOW)).toBeDefined()
    await say()
    expect(button(LOW)).toBeUndefined()
  })

  it('names what uses the most and opens the chat', async () => {
    await say(memory(1))
    await press(LOW)
    expect(document.body.textContent).toContain('512 MB left')
    expect(document.body.textContent).toContain('rustc (14 processes)')
    expect(document.body.textContent).toContain('9.0 GB')
    await press('Build the shop')
    expect(engine.openConversation).toHaveBeenCalledWith('s_1')
  })

  it('stays hidden until it is over, also after a reload, and tells the next', async () => {
    await say(memory(1))
    await press(LOW)
    await press(/Hide until/)
    expect(button(LOW)).toBeUndefined()
    await act(async () => root.unmount())
    root = createRoot(container)
    await render()
    await say(memory(1))
    expect(button(LOW)).toBeUndefined()
    await say(memory(2))
    expect(button(LOW)).toBeDefined()
  })

  it('comes back by itself when the hour is over', async () => {
    vi.useFakeTimers()
    await say(memory(1))
    await press(LOW)
    await press(/1 hour/)
    expect(button(LOW)).toBeUndefined()
    await act(async () => vi.advanceTimersByTime(3_599_000))
    expect(button(LOW)).toBeUndefined()
    await act(async () => vi.advanceTimersByTime(2_000))
    expect(button(LOW)).toBeDefined()
    expect(button(/Hide until/)).toBeUndefined()
  })

  it('stays closed for the next trouble when one ends while it is open', async () => {
    await say(memory(1))
    await press(LOW)
    expect(button(/Hide until/)).toBeDefined()
    await say()
    await say(memory(2))
    expect(button(LOW)).toBeDefined()
    expect(button(/Hide until/)).toBeUndefined()
  })

  it('asks when the worker is back, whose events of that time are gone', async () => {
    await say(memory(1))
    engine.present = false
    await render()
    expect(button(LOW)).toBeUndefined()
    let answer: (event: unknown) => void = () => {}
    engine.asked = new Promise((resolve) => {
      answer = resolve
    })
    engine.present = true
    await render()
    await act(async () => answer({ at: 1, troubles: [memory(1)] }))
    expect(button(LOW)).toBeDefined()
  })

  it('drops an answer that an event has overtaken, whatever the clocks say', async () => {
    engine.present = false
    await render()
    let answer: (event: unknown) => void = () => {}
    engine.asked = new Promise((resolve) => {
      answer = resolve
    })
    engine.present = true
    await render()
    await say()
    await act(async () => answer({ at: 99, troubles: [memory(1)] }))
    expect(button(LOW)).toBeUndefined()
  })

  it('goes when the worker that would say it is over has stopped', async () => {
    await say(memory(1))
    engine.present = false
    await render()
    expect(button(LOW)).toBeUndefined()
  })
})
