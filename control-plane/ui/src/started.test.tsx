// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { firstInstruction } from './api-company'
import { startedFacts, startedMood, useStarted } from './started'
import type { StartedWork } from './types'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const NOW = 1_000_000_000
const work = (over: Partial<StartedWork> = {}): StartedWork => ({ activity_id: 'a', external_id: 's', name: 'Fix it', kind: 'agent.session', project_id: 'p', observed_state: 'running', reason: null, started_at: NOW - 250_000, finished_at: null, line: null, cost_usd: null, ...over })

describe('a started work', () => {
  it('is finished once its session is between turns', () => {
    expect(startedMood(work())).toBe('running')
    expect(startedMood(work({ observed_state: 'starting' }))).toBe('running')
    expect(startedMood(work({ observed_state: 'waiting' }))).toBe('waits')
    expect(startedMood(work({ observed_state: 'completed', reason: 'idle' }))).toBe('done')
    expect(startedMood(work({ observed_state: 'failed' }))).toBe('failed')
  })
  it('says how long in whole minutes, and the cost only when it was measured', () => {
    expect(startedFacts(work(), NOW)).toEqual(['4 min'])
    expect(startedFacts(work({ started_at: NOW - 8000 }), NOW)).toEqual(['8 s'])
    expect(startedFacts(work({ observed_state: 'completed', finished_at: NOW - 130_000, cost_usd: 0 }), NOW)).toEqual(['2 min', '$0.00'])
    expect(startedFacts(work({ observed_state: 'completed' }), NOW)).toEqual([])
  })
})

describe('the instruction of Run again', () => {
  const says = (answer: unknown) => ({ call: async () => answer }) as unknown as Host['iii']
  it('is the first thing the person said, without its images', async () => {
    expect(await firstInstruction(says({ messages: [{ message: { content: [{ type: 'text', text: 'Fix' }, { type: 'image' }, { type: 'text', text: 'it' }] } }] }), 's')).toBe('Fix\n\nit')
    expect(await firstInstruction(says({ messages: [] }), 's')).toBe('')
  })
})

describe('the list', () => {
  const mounted: Array<() => void> = []
  afterEach(() => {
    for (const unmount of mounted.splice(0)) unmount()
  })
  async function page(items: StartedWork[]) {
    const watched = new Set<string>()
    const call = vi.fn(async (id: string) => (id === 'control-plane::work::started' ? { items } : { ok: true }))
    const observe = ({ function_id }: { function_id: string }) => {
      watched.add(function_id)
      return () => watched.delete(function_id)
    }
    const host = { iii: { browserId: 'tab', call, on: () => () => undefined, observe, addConnectionStateListener: (l: (s: string) => void) => (l('connected'), () => undefined) } } as unknown as Host
    const root = createRoot(document.createElement('div'))
    let now!: ReturnType<typeof useStarted>
    function Probe({ open }: { open: string | null }) {
      now = useStarted(host, open)
      return null
    }
    const show = (open: string | null) => act(async () => root.render(<Probe open={open} />))
    mounted.push(() => act(() => root.unmount()))
    await show(null)
    return { show, watched, opened: () => call.mock.calls.filter(([id]) => id === 'control-plane::work::opened').map((c) => (c as unknown[])[1]), ids: () => now.items.map((w) => w.activity_id), leave: (id: string) => act(async () => now.leave(id)) }
  }

  it('keeps the row of the open detail until it closes, and then it is gone for good', async () => {
    const list = await page([work(), work({ activity_id: 'b' })])
    await list.show('b')
    expect(list.ids()).toEqual(['a', 'b'])
    expect(list.opened()).toEqual([])
    await list.show(null)
    expect(list.ids()).toEqual(['a'])
    expect(list.opened()).toEqual([{ activity_id: 'b' }])
  })
  it('leaves at once when it is put away', async () => {
    const list = await page([work()])
    await list.leave('a')
    expect(list.ids()).toEqual([])
    expect(list.opened()).toEqual([{ activity_id: 'a' }])
  })
  it('follows the samples only while something runs', async () => {
    expect((await page([work()])).watched).toContain('control-plane::on-resources-sampled')
    expect((await page([work({ observed_state: 'completed' })])).watched).not.toContain('control-plane::on-resources-sampled')
  })
})
