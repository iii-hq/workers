// @vitest-environment jsdom

import { act, useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  ApprovalGateGone,
  GATE_ANSWERS_MS,
  resetApprovalModesForTests,
} from '@/lib/approval-mode'
import {
  type ApprovalSettings,
  getApprovalSettings,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import { useGateThere } from './use-approval-gate-status'
import { useApprovalSettings } from './use-approval-settings'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const base: ApprovalSettings = {
  mode: 'manual',
  always_allow: [],
  approved_always: [],
  mode_set_at: 1,
}

vi.mock('@/lib/backend/approval-gate-config', () => ({
  loadApprovalGateDefaults: vi.fn(),
}))
vi.mock('@/lib/backend/approval-settings', async (orig) => ({
  ...(await orig<typeof import('@/lib/backend/approval-settings')>()),
  getApprovalSettings: vi.fn(async () => base),
  setApprovalMode: vi.fn(async () => base),
  // Never settles: the test observes the optimistic state.
  approveAlways: vi.fn(() => new Promise(() => {})),
}))

type Hook = ReturnType<typeof useApprovalSettings>

async function mount(gate = true) {
  let hook: Hook | undefined
  function Probe({ gate }: { gate: boolean }) {
    hook = useApprovalSettings('s', gate)
    return null
  }
  const root = createRoot(document.createElement('div'))
  const show = (gate: boolean) =>
    act(async () => root.render(<Probe gate={gate} />))
  await show(gate)
  return Object.assign(() => hook as Hook, { show })
}

beforeEach(() => resetApprovalModesForTests())

describe('approveAlways optimistic entry', () => {
  it('carries the namespace and dedups on (namespace, function_id)', async () => {
    const get = await mount()
    await act(async () => {
      void get().approveAlways('state::list', 'laptop')
      void get().approveAlways('state::list', 'other')
      void get().approveAlways('state::list', 'laptop')
      void get().approveAlways('state::list')
      void get().approveAlways('state::list')
    })
    expect(
      get().settings.approved_always.map((e) => [e.namespace, e.function_id]),
    ).toEqual([
      ['laptop', 'state::list'],
      ['other', 'state::list'],
      [undefined, 'state::list'],
    ])
    expect(get().settings.approved_always[2]).not.toHaveProperty('namespace')
  })
})

describe('a pick the gate refuses', () => {
  it('says why, beside the mode that holds, until it is dismissed', async () => {
    const get = await mount()
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('not today'))
    await act(async () => get().setMode('full'))
    expect(get()).toMatchObject({ mode: 'manual', refused: 'not today' })
    act(() => get().dismissRefused())
    expect(get()).toMatchObject({ mode: 'manual', refused: undefined })
  })
})

describe('an engine without the approval gate', () => {
  it('has no mode and nothing to wait for', async () => {
    vi.mocked(getApprovalSettings).mockClear()
    const get = await mount(false)
    expect(getApprovalSettings).not.toHaveBeenCalled()
    expect(get()).toMatchObject({ mode: undefined, loading: false })
    expect(get().settled()).toBeNull()
  })

  it('has a send that began before the gate was known wait as well', async () => {
    const get = await mount(false)
    const { settled } = get()
    await get.show(true)
    vi.mocked(getApprovalSettings).mockReturnValueOnce(new Promise(() => {}))
    await get.show(false)
    await get.show(true)
    expect(settled()).not.toBeNull()
  })

  it('refuses a message that waits when the gate goes away, and names no old mode when it is back', async () => {
    let answer = (_: ApprovalSettings) => {}
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((resolve) => (answer = resolve)),
    )
    const get = await mount()
    expect(get()).toMatchObject({ mode: undefined, loading: true })
    const sent = vi.fn()
    const refused = vi.fn()
    get().settled()?.then(sent, refused)
    await get.show(false)
    expect(refused).toHaveBeenCalledExactlyOnceWith(
      expect.any(ApprovalGateGone),
    )
    await act(async () => answer({ ...base, mode: 'full' }))
    expect(sent).not.toHaveBeenCalled()
    // What is sent now starts on an engine that is known to have no gate.
    expect(get().settled()).toBeNull()
    let back = (_: ApprovalSettings) => {}
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((resolve) => (back = resolve)),
    )
    await get.show(true)
    expect(get().mode).toBeUndefined()
    await act(async () => back({ ...base, mode: 'auto' }))
    expect(get().mode).toBe('auto')
  })
})

it('does not send under a mode that was picked and never confirmed', async () => {
  let taken = (_: ApprovalSettings) => {}
  vi.mocked(setApprovalMode).mockReturnValueOnce(
    new Promise((resolve) => (taken = resolve)),
  )
  const get = await mount()
  await act(async () => void get().setMode('full'))
  const sent = vi.fn()
  const refused = vi.fn()
  get().settled()?.then(sent, refused)
  await get.show(false)
  expect(refused).toHaveBeenCalledExactlyOnceWith(expect.any(ApprovalGateGone))
  // Nor by itself once the gate is back and has it.
  await get.show(true)
  await act(async () => taken({ ...base, mode: 'full' }))
  expect(sent).not.toHaveBeenCalled()
})

describe('while nobody knows whether there is a gate', () => {
  const asking = { present: false, loading: true }
  const there = { present: true, loading: false }
  const none = { present: false, loading: false }

  /** The chats, and in them the view of one, as on the page. */
  async function open() {
    let hook: Hook | undefined
    function View({ gate }: { gate: ReturnType<typeof useGateThere> }) {
      hook = useApprovalSettings('s', false, gate)
      return null
    }
    function Chats({ status, view }: { status: typeof asking; view: boolean }) {
      const gate = useGateThere(status)
      return view ? <View gate={gate} /> : null
    }
    const root = createRoot(document.createElement('div'))
    const show = (status: typeof asking, view = true) =>
      act(async () => root.render(<Chats status={status} view={view} />))
    await show(asking)
    const sent = vi.fn()
    const refused = vi.fn()
    hook?.settled()?.then(sent, refused)
    await act(async () => {})
    expect(sent).not.toHaveBeenCalled()
    return { show, sent, refused, settled: () => (hook as Hook).settled() }
  }

  let answer: (settings: ApprovalSettings) => void
  beforeEach(() => {
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
  })
  afterEach(() => {
    vi.mocked(getApprovalSettings).mockReset()
    vi.mocked(getApprovalSettings).mockImplementation(async () => base)
    vi.useRealTimers()
  })

  it('has a message wait for that, and then for the mode', async () => {
    const { show, sent } = await open()
    await show(there)
    expect(sent).not.toHaveBeenCalled()
    await act(async () => answer(base))
    expect(sent).toHaveBeenCalledOnce()
  })

  it('has it wait as well when another chat is opened meanwhile', async () => {
    const { show, sent } = await open()
    await show(asking, false)
    await show(there, false)
    expect(sent).not.toHaveBeenCalled()
    await act(async () => answer(base))
    expect(sent).toHaveBeenCalledOnce()
  })

  it('has one wait that is sent as the view opens', async () => {
    const sent = vi.fn()
    function Composer({ settled }: { settled: Hook['settled'] }) {
      useEffect(() => void settled()?.then(sent), [settled])
      return null
    }
    function View() {
      const { settled } = useApprovalSettings('s', false, useGateThere(there))
      return <Composer settled={settled} />
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<View />))
    expect(getApprovalSettings).toHaveBeenCalled()
    expect(sent).not.toHaveBeenCalled()
    await act(async () => answer(base))
    expect(sent).toHaveBeenCalledOnce()
  })

  it('lets it go once the engine says there is none', async () => {
    const { show, sent, settled } = await open()
    await show(none)
    expect(sent).toHaveBeenCalledOnce()
    expect(getApprovalSettings).not.toHaveBeenCalled()
    expect(settled()).toBeNull()
  })

  it('refuses it when no answer comes, and says what is missing', async () => {
    vi.useFakeTimers()
    const { refused } = await open()
    await act(async () => vi.advanceTimersByTimeAsync(GATE_ANSWERS_MS - 1))
    expect(refused).not.toHaveBeenCalled()
    await act(async () => vi.advanceTimersByTimeAsync(1))
    expect(refused).toHaveBeenCalledOnce()
    expect(String(refused.mock.calls[0][0])).toContain('whether there is')
  })
})
