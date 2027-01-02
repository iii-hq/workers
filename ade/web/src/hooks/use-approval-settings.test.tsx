// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  addAlwaysAllow,
  approveAlways,
  getApprovalSettings,
  removeAlwaysAllow,
  setApprovalMode,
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
  setApprovalMode: vi.fn(),
  addAlwaysAllow: vi.fn(),
  removeAlwaysAllow: vi.fn(),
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

it.each(['answered', 'still under way'])(
  'keeps a mode chosen during the read on return, its save %s',
  async (save) => {
    const get = await mount()
    const chosen: ApprovalSettings = { ...base, mode: 'full', mode_set_at: 2 }
    let saved = () => {}
    vi.mocked(setApprovalMode).mockReturnValueOnce(
      new Promise((done) => {
        saved = () => done(chosen)
      }),
    )
    let read = () => {}
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((done) => {
        read = () => done(base)
      }),
    )
    await act(async () => engineReturned())
    await act(async () => void get().setMode('full'))
    // The next read knows of it, and of a tool allowed elsewhere.
    vi.mocked(getApprovalSettings).mockResolvedValueOnce({
      ...chosen,
      always_allow: [
        { function_id: 'state::list', granted_at: 1, granted_by: 'user_click' },
      ],
    })
    for (const step of save === 'answered' ? [saved, read] : [read, saved]) {
      await act(async () => step())
      expect(get().settings.mode).toBe('full')
    }
    expect(get().settings.always_allow).toHaveLength(1)
  },
)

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

// Prevents: a page that says it asks while the gate lets calls go ahead.
it('shows what the gate goes by while the defaults cannot be read, and sets them on return', async () => {
  const empty = {
    ...base,
    mode: 'auto' as const,
    mode_set_at: 0,
    source: 'defaults' as const,
  }
  vi.mocked(getApprovalSettings)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(empty)
  vi.mocked(loadApprovalGateDefaults)
    .mockRejectedValueOnce(notConnectedError())
    .mockResolvedValueOnce({
      defaultMode: 'full',
      allowlist: [],
      functionPolicy: {},
    })
  vi.mocked(setApprovalMode)
    .mockClear()
    .mockResolvedValueOnce({ ...base, mode: 'full' })
  const get = await mount()
  expect(get().loaded).toBe(true)
  expect(get().settings.mode).toBe('auto')
  expect(setApprovalMode).not.toHaveBeenCalled()
  await act(async () => engineReturned())
  expect(get().settings.mode).toBe('full')
})

// Prevents: a page that says Manual while the gate goes by the default it took.
it('reads the mode again when setting the defaults fails', async () => {
  const empty = { ...base, mode_set_at: 0, source: 'defaults' as const }
  vi.mocked(getApprovalSettings)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce({ ...base, mode: 'auto', mode_set_at: 2 })
  vi.mocked(loadApprovalGateDefaults).mockResolvedValueOnce({
    defaultMode: 'auto',
    allowlist: [],
    functionPolicy: {},
  })
  vi.mocked(setApprovalMode)
    .mockClear()
    .mockRejectedValueOnce({ code: 'TIMEOUT' })
  const get = await mount()
  expect(get().loaded).toBe(true)
  expect(get().settings.mode).toBe('auto')
  // Never set a second time: the first may have arrived.
  expect(setApprovalMode).toHaveBeenCalledOnce()
})

it('ends loading when somebody picks a mode while the defaults are written', async () => {
  const empty = { ...base, mode_set_at: 0, source: 'defaults' as const }
  vi.mocked(getApprovalSettings)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce({ ...base, mode: 'manual', mode_set_at: 2 })
  vi.mocked(loadApprovalGateDefaults).mockResolvedValueOnce({
    defaultMode: 'auto',
    allowlist: [],
    functionPolicy: {},
  })
  let written = () => {}
  vi.mocked(setApprovalMode)
    .mockReturnValueOnce(
      new Promise((resolve) => {
        written = () => resolve({ ...base, mode: 'auto' })
      }),
    )
    .mockResolvedValueOnce({ ...base, mode: 'manual', mode_set_at: 2 })
  vi.mocked(setApprovalMode).mockClear()
  const get = await mount()
  expect(get().loaded).toBe(false)
  await act(async () => void get().setMode('manual'))
  // Both at once, the gate could store the defaults last.
  expect(setApprovalMode).toHaveBeenCalledExactlyOnceWith('s', 'auto')
  expect(get().settings.mode).toBe('manual')
  await act(async () => written())
  expect(setApprovalMode).toHaveBeenLastCalledWith('s', 'manual')
  expect(get().loaded).toBe(true)
  expect(get().settings.mode).toBe('manual')
})

it('never seeds stored grants with a zero mode timestamp', async () => {
  vi.mocked(getApprovalSettings).mockReset()
  vi.mocked(loadApprovalGateDefaults).mockClear()
  vi.mocked(getApprovalSettings).mockResolvedValueOnce({
    ...base,
    mode_set_at: 0,
    source: 'stored',
  })
  await mount()
  expect(loadApprovalGateDefaults).not.toHaveBeenCalled()
})

describe('a change that could not be saved', () => {
  const kept = {
    function_id: 'state::get',
    granted_at: 1,
    granted_by: 'user_click' as const,
  }
  const held = { ...base, mode: 'auto' as const, always_allow: [kept] }
  const offline = new Error('offline')

  async function open() {
    vi.mocked(getApprovalSettings).mockReset().mockResolvedValue(held)
    vi.mocked(setApprovalMode).mockReset()
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    onTestFinished(() => error.mockRestore())
    return mount()
  }

  // The answer can come before React has drawn the change, so each is awaited
  // in the same step.
  it('sets the mode back to what the gate said', async () => {
    const get = await open()
    vi.mocked(setApprovalMode).mockRejectedValueOnce(offline)
    await act(async () => get().setMode('full'))
    expect(get().settings).toEqual(held)
  })

  it('leaves a mode that was picked after it', async () => {
    const get = await open()
    vi.mocked(setApprovalMode)
      .mockRejectedValueOnce(offline)
      .mockResolvedValueOnce({ ...held, mode: 'manual' })
    await act(async () => {
      await Promise.all([get().setMode('full'), get().setMode('manual')])
    })
    expect(get().settings.mode).toBe('manual')
  })

  it('takes an added function out again', async () => {
    const get = await open()
    vi.mocked(addAlwaysAllow).mockRejectedValueOnce(offline)
    await act(async () => get().addAlwaysAllow('state::list'))
    expect(get().settings).toEqual(held)
  })

  it('puts a removed function back', async () => {
    const get = await open()
    vi.mocked(removeAlwaysAllow).mockRejectedValueOnce(offline)
    await act(async () => get().removeAlwaysAllow('state::get'))
    expect(get().settings).toEqual(held)
  })

  it('takes only its own yes for all out again', async () => {
    const get = await open()
    vi.mocked(approveAlways)
      .mockReturnValueOnce(new Promise(() => {}))
      .mockRejectedValueOnce(offline)
    await act(async () => {
      void get().approveAlways('state::list', 'other')
      await expect(
        get().approveAlways('state::list', 'laptop'),
      ).rejects.toThrow('offline')
    })
    expect(
      get().settings.approved_always.map((e) => [e.namespace, e.function_id]),
    ).toEqual([['other', 'state::list']])
  })
})
