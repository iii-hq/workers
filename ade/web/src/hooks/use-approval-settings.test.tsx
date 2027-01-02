// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import {
  type ApprovalSettings,
  getApprovalSettings,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import { modeChanges, useApprovalSettings } from './use-approval-settings'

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
  getApprovalSettings: vi.fn(async () => ({
    settings: base,
    lockedReason: null,
  })),
  // Never settles: the test observes the optimistic state.
  approveAlways: vi.fn(() => new Promise(() => {})),
  setApprovalMode: vi.fn(),
}))

async function mount() {
  let hook: ReturnType<typeof useApprovalSettings> | undefined
  function Probe() {
    hook = useApprovalSettings('s')
    return null
  }
  const root = createRoot(document.createElement('div'))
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

describe('a refused change of the mode', () => {
  it('puts the mode back and says why, until another change is tried', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const get = await mount()
    vi.mocked(setApprovalMode).mockRejectedValueOnce({
      code: 'approval/not_a_decider',
      message: 'This caller may not decide.',
    })
    await act(async () => get().setMode('full'))
    expect(get().settings.mode).toBe('manual')
    expect(get().modeError).toContain('This caller may not decide.')

    vi.mocked(setApprovalMode).mockResolvedValueOnce({ ...base, mode: 'auto' })
    await act(async () => get().setMode('auto'))
    expect(get().settings.mode).toBe('auto')
    expect(get().modeError).toBeNull()
    quiet.mockRestore()
  })

  it('shows what the gate holds after two quick changes it refused', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const get = await mount()
    vi.mocked(setApprovalMode)
      .mockRejectedValueOnce(new Error('first'))
      .mockRejectedValueOnce(new Error('second'))
    vi.mocked(getApprovalSettings).mockResolvedValueOnce({
      settings: base,
      lockedReason: 'Not in the list.',
    })
    await act(async () => {
      const first = get().setMode('full')
      await Promise.all([first, get().setMode('auto')])
    })
    expect(get().settings.mode).toBe('manual')
    expect(get().modeError).toBe('second')
    // The list was narrowed while the chat was open.
    expect(get().lockedReason).toBe('Not in the list.')
    await act(async () => get().dismissModeError())
    expect(get().modeError).toBeNull()
    quiet.mockRestore()
  })

  it('keeps the mode the gate last confirmed when it cannot be asked', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    vi.mocked(getApprovalSettings).mockResolvedValueOnce({
      settings: { ...base, mode: 'full' },
      lockedReason: null,
    })
    const get = await mount()
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('away'))
    vi.mocked(getApprovalSettings).mockRejectedValueOnce(new Error('away'))
    await act(async () => get().setMode('manual'))
    expect(get().settings.mode).toBe('full')
    expect(get().modeError).toBe('away')
    quiet.mockRestore()
  })

  it('shows the mode of a slow change when a later one is refused', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const get = await mount()
    // As the gate does it: what it holds changes when the slow answer comes.
    let holds = base
    let answer = () => {}
    vi.mocked(setApprovalMode)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = () => {
              holds = { ...base, mode: 'full' }
              resolve(holds)
            }
          }),
      )
      .mockRejectedValueOnce(new Error('second'))
    vi.mocked(getApprovalSettings).mockImplementationOnce(async () => ({
      settings: holds,
      lockedReason: null,
    }))
    let changes: Promise<unknown> = Promise.resolve()
    await act(async () => {
      changes = Promise.all([get().setMode('full'), get().setMode('auto')])
    })
    await act(async () => {
      answer()
      await changes
    })
    expect(get().settings.mode).toBe('full')
    expect(get().modeError).toBe('second')
    quiet.mockRestore()
  })

  it('sends quick changes in the order they were made', async () => {
    const get = await mount()
    vi.mocked(setApprovalMode).mockClear()
    let answer = () => {}
    vi.mocked(setApprovalMode)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = () => resolve({ ...base, mode: 'full' })
          }),
      )
      .mockResolvedValueOnce(base)
    let changes: Promise<unknown> = Promise.resolve()
    await act(async () => {
      changes = Promise.all([get().setMode('full'), get().setMode('manual')])
    })
    // The picker shows the last pick at once; the gate gets it second.
    expect(get().settings.mode).toBe('manual')
    expect(setApprovalMode).toHaveBeenCalledTimes(1)
    await act(async () => {
      answer()
      await changes
    })
    expect(vi.mocked(setApprovalMode).mock.calls).toEqual([
      ['s', 'full'],
      ['s', 'manual'],
    ])
    expect(get().settings.mode).toBe('manual')
  })

  it('keeps the order when the chat is left and opened again meanwhile', async () => {
    // As the gate does it: each change holds once its answer is made.
    let holds = base
    const hold = (mode: ApprovalSettings['mode']) => {
      holds = { ...base, mode }
      return holds
    }
    vi.mocked(getApprovalSettings).mockImplementation(async () => ({
      settings: holds,
      lockedReason: null,
    }))
    vi.mocked(setApprovalMode).mockClear()
    let answer = () => {}
    vi.mocked(setApprovalMode)
      .mockImplementationOnce(
        (_, mode) =>
          new Promise((resolve) => {
            answer = () => resolve(hold(mode))
          }),
      )
      .mockImplementation(async (_, mode) => hold(mode))
    const left = await mount()
    await act(async () => {
      void left().setMode('auto')
      void left().setMode('full')
    })
    const opened = await mount()
    let last: Promise<unknown> = Promise.resolve()
    await act(async () => {
      last = opened().setMode('manual')
    })
    expect(setApprovalMode).toHaveBeenCalledTimes(1)
    await act(async () => {
      answer()
      await last
      // The view that was left reads what holds now.
      await new Promise((resolve) => setTimeout(resolve))
    })
    // Full was given up before its turn came.
    expect(vi.mocked(setApprovalMode).mock.calls).toEqual([
      ['s', 'auto'],
      ['s', 'manual'],
    ])
    expect(holds.mode).toBe('manual')
    expect(opened().settings.mode).toBe('manual')
    expect(left().settings.mode).toBe('manual')
    vi.mocked(setApprovalMode).mockReset()
    vi.mocked(getApprovalSettings).mockImplementation(async () => ({
      settings: base,
      lockedReason: null,
    }))
  })

  it('tells a send when the mode holds, or that it was refused', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const get = await mount()
    expect(modeChanges('s')).toBeNull()
    vi.mocked(setApprovalMode).mockResolvedValueOnce({ ...base, mode: 'auto' })
    await act(async () => {
      void get().setMode('auto')
      await expect(modeChanges('s')).resolves.toBeUndefined()
    })
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('no'))
    await act(async () => {
      void get().setMode('full')
      await expect(modeChanges('s')).rejects.toThrow('no')
    })
    expect(modeChanges('s')).toBeNull()
    quiet.mockRestore()
  })

  it('says nothing of a refused change once a later one was made', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const get = await mount()
    vi.mocked(setApprovalMode)
      .mockRejectedValueOnce(new Error('first'))
      .mockResolvedValueOnce({ ...base, mode: 'auto' })
    await act(async () => {
      const first = get().setMode('full')
      await Promise.all([first, get().setMode('auto')])
    })
    expect(get().settings.mode).toBe('auto')
    expect(get().modeError).toBeNull()
    quiet.mockRestore()
  })
})

describe('a console that may not change the mode', () => {
  it('says why, and seeds no defaults it would be refused', async () => {
    vi.mocked(getApprovalSettings).mockResolvedValueOnce({
      settings: { ...base, mode: 'full', mode_set_at: 0 },
      lockedReason: 'Not in the list.',
    })
    vi.mocked(setApprovalMode).mockClear()
    const get = await mount()
    expect(get().settings.mode).toBe('full')
    expect(get().lockedReason).toBe('Not in the list.')
    expect(setApprovalMode).not.toHaveBeenCalled()
  })
})
