// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { resetApprovalModesForTests } from '@/lib/approval-mode'
import {
  type ApprovalSettings,
  getApprovalSettings,
} from '@/lib/backend/approval-settings'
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

  it('lets a message go that waits when the gate goes away, and names no old mode when it is back', async () => {
    let answer = (_: ApprovalSettings) => {}
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((resolve) => (answer = resolve)),
    )
    const get = await mount()
    expect(get()).toMatchObject({ mode: undefined, loading: true })
    const sent = vi.fn()
    void get().settled()?.then(sent)
    await get.show(false)
    expect(sent).toHaveBeenCalledOnce()
    await act(async () => answer({ ...base, mode: 'full' }))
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
