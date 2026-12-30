// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  observe: vi.fn(),
  dispose: vi.fn(),
  changed: { current: (_event: unknown) => {} },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () =>
    Promise.resolve({
      browserId: 'b',
      call: mocks.call,
      observe: mocks.observe,
      on: (_id: string, handler: (event: unknown) => void) => {
        mocks.changed.current = handler
        return () => {}
      },
    }),
}))

import { LINKS_SETTLE_MS, useLinkedItems } from './use-linked-items'

const named = {
  id: 'issue:kanban#5',
  kind: 'issue',
  provider: 'kanban',
  key: '5',
  label: 'KAN-5',
}
const chat = (id: string, ...linked_items: unknown[]) => ({
  id,
  sessionMetadata: { linked_items },
})
const answer = (title: string) => ({
  session_id: 'main',
  items: [{ ...named, title, state: { category: 'open' } }],
})

let root: Root
let shown: ReturnType<typeof useLinkedItems>

function Probe(props: {
  holder: Parameters<typeof useLinkedItems>[0]
  active: boolean
  since: string
}) {
  shown = useLinkedItems(props.holder, props.active, props.since)
  return null
}

async function show(holder = chat('main', named), active = true, since = '') {
  await act(async () => {
    root.render(<Probe holder={holder} active={active} since={since} />)
  })
}

beforeEach(() => {
  vi.useFakeTimers()
  mocks.call.mockReset().mockResolvedValue(answer('Fix the till'))
  mocks.dispose.mockReset()
  mocks.observe.mockReset().mockReturnValue(mocks.dispose)
  root = createRoot(document.createElement('div'))
})

afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

describe('useLinkedItems', () => {
  it('asks how the items stand while they are in sight', async () => {
    await show(chat('main', named), false)
    expect(shown[0].title).toBeUndefined()
    expect(mocks.call).not.toHaveBeenCalled()
    await show()
    expect(mocks.call.mock.calls).toEqual([
      ['harness::links', { session_id: 'main' }],
    ])
    expect(shown[0]).toMatchObject({
      id: named.id,
      title: 'Fix the till',
      state: { category: 'open' },
    })
    expect(mocks.observe.mock.calls[0][0]).toEqual({
      function_id: 'harness::links::on-changed',
      filters: { 'input.session_id': { $eq: 'main' } },
    })
  })

  it('asks nothing for a chat without links', async () => {
    await show(chat('main'))
    expect(shown).toEqual([])
    expect(mocks.call).not.toHaveBeenCalled()
    expect(mocks.observe).not.toHaveBeenCalled()
  })

  it('asks again after a turn, and once for several changes', async () => {
    await show()
    await show(chat('main', named), true, 'done')
    expect(mocks.call).toHaveBeenCalledTimes(2)
    mocks.call.mockResolvedValue(answer('Fix the till, again'))
    const event = { session_id: 'main', item_ids: [named.id], timestamp: 1 }
    await act(async () => {
      mocks.changed.current(event)
      mocks.changed.current(event)
      await vi.advanceTimersByTimeAsync(LINKS_SETTLE_MS)
    })
    expect(mocks.call).toHaveBeenCalledTimes(3)
    expect(shown[0].title).toBe('Fix the till, again')
    await show(chat('main', named), false, 'done')
    expect(mocks.dispose).toHaveBeenCalledTimes(1)
    expect(shown[0].title).toBe('Fix the till, again')
  })

  it('takes the answer of the newest question', async () => {
    let late: (value: unknown) => void = () => {}
    mocks.call.mockReturnValueOnce(
      new Promise((resolve) => {
        late = resolve
      }),
    )
    await show()
    mocks.call.mockResolvedValue(answer('New'))
    await show(chat('main', named), true, 'done')
    await act(async () => late(answer('Old')))
    expect(shown[0].title).toBe('New')
  })

  it('shows another chat’s items without what was read of the last one', async () => {
    await show()
    mocks.call.mockReturnValue(new Promise(() => {}))
    await show(chat('other', named))
    expect(shown[0].title).toBeUndefined()
  })

  it('leaves the items as they are where the harness cannot say', async () => {
    mocks.call.mockRejectedValue({ code: 'function_not_found' })
    mocks.observe.mockImplementation(() => {
      throw new Error('no such function')
    })
    const old = {
      ...named,
      id: 'old',
      title: 'Old',
      state: { category: 'closed' },
    }
    await show(chat('main', named, old))
    expect(shown[0]).toMatchObject({ label: 'KAN-5', title: undefined })
    expect(shown[1]).toMatchObject({
      title: 'Old',
      state: { category: 'closed' },
    })
  })
})
