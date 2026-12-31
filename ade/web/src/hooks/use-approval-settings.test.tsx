// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  getApprovalSettings,
} from '@/lib/backend/approval-settings'
import { engineReturned, notConnectedError } from '@/lib/engine-return'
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
  // Never settles: the test observes the optimistic state.
  approveAlways: vi.fn(() => new Promise(() => {})),
}))

async function mount() {
  let hook: ReturnType<typeof useApprovalSettings> | undefined
  function Probe() {
    hook = useApprovalSettings('s')
    return null
  }
  const root = createRoot(document.createElement('div'))
  onTestFinished(() => {
    act(() => root.unmount())
  })
  await act(async () => root.render(<Probe />))
  return () => hook as ReturnType<typeof useApprovalSettings>
}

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

it('shows a mode changed elsewhere during a break', async () => {
  const get = await mount()
  expect(get().settings.mode).toBe('manual')
  vi.mocked(getApprovalSettings).mockResolvedValueOnce({
    ...base,
    mode: 'auto',
  })
  await act(async () => engineReturned())
  expect(get().settings.mode).toBe('auto')
})

it('does not seed a loaded session again on return', async () => {
  await mount()
  vi.mocked(getApprovalSettings).mockResolvedValueOnce({
    ...base,
    mode_set_at: 0,
  })
  await act(async () => engineReturned())
  expect(loadApprovalGateDefaults).not.toHaveBeenCalled()
})

it('claims no mode without a connection, and reads it once that is back', async () => {
  vi.mocked(getApprovalSettings).mockRejectedValueOnce(notConnectedError())
  const get = await mount()
  expect(get().loaded).toBe(false)
  vi.mocked(getApprovalSettings).mockResolvedValueOnce({
    ...base,
    mode: 'auto',
  })
  await act(async () => engineReturned())
  expect(get().loaded).toBe(true)
  expect(get().settings.mode).toBe('auto')
})
