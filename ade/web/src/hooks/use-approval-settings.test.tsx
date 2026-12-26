// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type ApprovalSettings,
  addAlwaysAllow,
  approveAlways,
  getApprovalSettings,
  removeAlwaysAllow,
  setApprovalMode,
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
  // Never settles: the test observes the optimistic state.
  approveAlways: vi.fn(() => new Promise(() => {})),
  setApprovalMode: vi.fn(),
  addAlwaysAllow: vi.fn(),
  removeAlwaysAllow: vi.fn(),
}))

let mounted: Root | undefined
let setEnabled: (enabled: boolean) => Promise<void>
/** Each test has a chat of its own: a watch goes on after its chat is closed. */
let chat = 0
beforeEach(() => {
  chat += 1
})
async function mount(renders: boolean[] = []) {
  let hook: ReturnType<typeof useApprovalSettings> | undefined
  function Probe({ enabled = true }: { enabled?: boolean }) {
    hook = useApprovalSettings(`s${chat}`, enabled)
    renders.push(hook.loaded)
    return null
  }
  const root = createRoot(document.createElement('div'))
  mounted = root
  setEnabled = (enabled) =>
    act(async () => root.render(<Probe enabled={enabled} />))
  await setEnabled(false)
  await setEnabled(true)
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

describe('the mode that shows is the one the gate says', () => {
  const read = vi.mocked(getApprovalSettings)
  const set = vi.mocked(setApprovalMode)
  const full: ApprovalSettings = { ...base, mode: 'full' }
  const later = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
  beforeEach(() => {
    vi.useFakeTimers()
    vi.spyOn(console, 'error').mockImplementation(() => {})
    read.mockReset().mockResolvedValue(full)
    set.mockReset()
  })
  afterEach(async () => {
    await act(async () => mounted?.unmount())
    vi.useRealTimers()
    vi.mocked(console.error).mockRestore()
    read.mockReset().mockResolvedValue(base)
  })

  it('shows none after a first read that failed, and the right one after the next', async () => {
    read.mockRejectedValueOnce(new Error('function not found'))
    const get = await mount()
    expect(get().loaded).toBe(false)
    await later(1_000)
    expect(get().loaded).toBe(true)
    expect(get().settings.mode).toBe('full')
    expect(get().modeNotice).toBeNull()
  })

  it('shows none before the first answer, not for one render', async () => {
    const renders: boolean[] = []
    await mount(renders)
    expect(renders.indexOf(true)).toBe(renders.length - 1)
  })

  it('shows none for as long as the gate is away', async () => {
    read.mockRejectedValue(new Error('function not found'))
    const get = await mount()
    for (let s = 0; s < 60; s += 5) {
      await later(5_000)
      expect(get().loaded).toBe(false)
    }
    read.mockResolvedValue(full)
    await later(10_000)
    expect(get().loaded).toBe(true)
    expect(get().settings.mode).toBe('full')
  })

  it('shows none while the gate hangs, and asks a gate that timed out again', async () => {
    let giveUp: (error: unknown) => void = () => {}
    read.mockReturnValueOnce(
      new Promise((_, reject) => {
        giveUp = reject
      }),
    )
    const get = await mount()
    await later(9_000)
    expect(get().loaded).toBe(false)
    await act(async () => giveUp({ code: 'TIMEOUT', message: 'late' }))
    expect(get().loaded).toBe(false)
    await later(1_000)
    expect(get().settings.mode).toBe('full')
    expect(get().loaded).toBe(true)
  })

  it('stops asking once a pick was answered', async () => {
    const get = await mount()
    set.mockResolvedValueOnce(base).mockRejectedValueOnce(new Error('no'))
    await act(async () => get().setMode('manual'))
    await act(async () => get().setMode('auto'))
    await act(async () => mounted?.unmount())
    await mount()
    const asked = read.mock.calls.length
    await later(60_000)
    expect(read.mock.calls.length).toBe(asked)
  })

  it('says why a pick was refused and shows what holds, also after two quick ones', async () => {
    const get = await mount()
    set
      .mockRejectedValueOnce(new Error('first'))
      .mockRejectedValueOnce(new Error('state is unavailable'))
    await act(async () => {
      const first = get().setMode('manual')
      await Promise.all([first, get().setMode('auto')])
    })
    expect(get().settings.mode).toBe('full')
    expect(get().loaded).toBe(true)
    expect(get().modeNotice).toEqual({
      kind: 'refused',
      reason: 'state is unavailable',
    })
    await act(async () => get().dismissModeNotice())
    expect(get().modeNotice).toBeNull()
  })

  it('says why a pick was refused after the gate went away and came back', async () => {
    const get = await mount()
    set.mockRejectedValueOnce(new Error('state is unavailable'))
    read.mockRejectedValueOnce(new Error('away'))
    await act(async () => void get().setMode('manual'))
    await setEnabled(false)
    await later(20_000)
    await setEnabled(true)
    expect(get().settings.mode).toBe('full')
    expect(get().modeNotice).toEqual({
      kind: 'refused',
      reason: 'state is unavailable',
    })
  })

  it.each([
    ['approveAlways', approveAlways],
    ['addAlwaysAllow', addAlwaysAllow],
    ['removeAlwaysAllow', removeAlwaysAllow],
  ] as const)(
    'keeps a mode that was picked while %s was on its way',
    async (name, rpc) => {
      read.mockResolvedValue(base)
      const get = await mount()
      const entry = {
        function_id: 'state::get',
        granted_at: 1,
        granted_by: 'user_click' as const,
      }
      const stored: ApprovalSettings = {
        ...base,
        always_allow: [entry],
        approved_always: [entry],
      }
      const settle: Array<(ok: boolean) => void> = []
      for (const _ of [1, 2])
        vi.mocked(rpc).mockReturnValueOnce(
          new Promise((resolve, reject) => {
            settle.push((ok) =>
              ok ? resolve(stored) : reject(new Error('no')),
            )
          }),
        )
      set.mockResolvedValueOnce({ ...base, mode: 'full' })
      await act(async () => {
        void get()[name]('state::list')
        void get()[name]('state::get')
      })
      await act(async () => get().setMode('full'))
      await act(async () => settle[0]?.(false))
      expect(get().settings.mode).toBe('full')
      await act(async () => settle[1]?.(true))
      expect(get().settings.mode).toBe('full')
      expect(get().settings.approved_always).toEqual([entry])
      expect(get().settings.always_allow).toEqual([entry])
      // The answer spoke of another mode, so the gate is asked, once.
      read.mockResolvedValue(full)
      const asked = read.mock.calls.length
      await later(60_000)
      expect(read.mock.calls.length).toBe(asked + 1)
      expect(get().settings.mode).toBe('full')
      expect(get().modeNotice).toBeNull()
    },
  )

  it('shows the older mode when it was written over a pick with a list', async () => {
    const get = await mount()
    let store: (settings: ApprovalSettings) => void = () => {}
    vi.mocked(approveAlways).mockReturnValueOnce(
      new Promise((resolve) => {
        store = resolve
      }),
    )
    await act(async () => void get().approveAlways('state::list'))
    set.mockResolvedValueOnce(base)
    await act(async () => get().setMode('manual'))
    await act(async () => store(full))
    expect(get().settings.mode).toBe('manual')
    await later(10_000)
    expect(get().settings.mode).toBe('full')
    expect(get().modeNotice).toEqual({ kind: 'late', mode: 'full' })
  })

  it('shows none between a pick that failed and the next answer', async () => {
    const get = await mount()
    set.mockRejectedValueOnce(new Error('no'))
    read.mockRejectedValueOnce(new Error('away'))
    await act(async () => void get().setMode('manual'))
    expect(get().loaded).toBe(false)
    await later(1_000)
    expect(get().loaded).toBe(true)
    expect(get().settings.mode).toBe('full')
  })

  it('shows the last pick once it is stored, though an earlier one failed', async () => {
    const get = await mount()
    // Refused, and its read is not answered yet.
    set.mockRejectedValueOnce(new Error('no')).mockResolvedValueOnce(base)
    read.mockRejectedValueOnce(new Error('away'))
    await act(async () => void get().setMode('auto'))
    expect(get().loaded).toBe(false)
    await act(async () => get().setMode('manual'))
    expect(get().loaded).toBe(true)
    expect(get().settings.mode).toBe('manual')
  })

  it('reads again when an earlier pick is stored after the last one', async () => {
    const get = await mount()
    let store: (settings: ApprovalSettings) => void = () => {}
    set
      .mockReturnValueOnce(
        new Promise((resolve) => {
          store = resolve
        }),
      )
      .mockResolvedValueOnce(base)
    await act(async () => {
      void get().setMode('full')
      await get().setMode('manual')
    })
    expect(get().settings.mode).toBe('manual')
    await act(async () => store({ ...base, mode: 'full' }))
    await later(10_000)
    expect(get().settings.mode).toBe('full')
    expect(get().modeNotice).toEqual({ kind: 'late', mode: 'full' })
  })

  it('leaves the last pick alone when an earlier one fails after it', async () => {
    const get = await mount()
    let refuse: (error: unknown) => void = () => {}
    set
      .mockReturnValueOnce(
        new Promise((_, reject) => {
          refuse = reject
        }),
      )
      .mockResolvedValueOnce(base)
    await act(async () => {
      void get().setMode('auto')
      await get().setMode('manual')
    })
    await act(async () => refuse(new Error('no')))
    expect(get().loaded).toBe(true)
    expect(get().settings.mode).toBe('manual')
    expect(get().modeNotice).toBeNull()
  })

  describe('a pick without an answer', () => {
    const noAnswer = { code: 'TIMEOUT', message: 'no answer' }
    async function pickFull() {
      read.mockResolvedValue(base)
      const get = await mount()
      set.mockRejectedValueOnce(noAnswer)
      await act(async () => get().setMode('full'))
      expect(get().settings.mode).toBe('manual')
      expect(get().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
      return get
    }

    it('shows the mode soon after a slow gate has stored it', async () => {
      const get = await pickFull()
      await later(20_000)
      expect(get().settings.mode).toBe('manual')
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().settings.mode).toBe('full')
      expect(get().modeNotice).toEqual({ kind: 'late', mode: 'full' })
    })

    it.each([
      ['answered', () => set.mockResolvedValueOnce(base)],
      ['refused', () => set.mockRejectedValueOnce(new Error('no'))],
    ])('is still watched after another pick that was %s', async (_, next) => {
      const get = await pickFull()
      next()
      await act(async () => get().setMode('manual'))
      expect(get().settings.mode).toBe('manual')
      expect(get().modeNotice).toBeNull()
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().settings.mode).toBe('full')
      expect(get().modeNotice).toEqual({ kind: 'late', mode: 'full' })
    })

    it('is watched from when that is said, after a sleep too', async () => {
      read.mockResolvedValue(base)
      const get = await mount()
      let giveUp: (error: unknown) => void = () => {}
      set.mockReturnValueOnce(
        new Promise((_, reject) => {
          giveUp = reject
        }),
      )
      await act(async () => void get().setMode('full'))
      await later(400_000)
      await act(async () => giveUp(noAnswer))
      expect(get().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().settings.mode).toBe('full')
    })

    it('is still watched when the chat was closed and opened again', async () => {
      await pickFull()
      await act(async () => mounted?.unmount())
      const get = await mount()
      expect(get().settings.mode).toBe('manual')
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().settings.mode).toBe('full')
    })

    it('is watched when the chat was closed and opened before the answer', async () => {
      read.mockResolvedValue(base)
      const get = await mount()
      set.mockReturnValueOnce(new Promise(() => {}))
      await act(async () => void get().setMode('full'))
      await act(async () => mounted?.unmount())
      const again = await mount()
      expect(again().settings.mode).toBe('manual')
      read.mockResolvedValue(full)
      await later(10_000)
      expect(again().settings.mode).toBe('full')
      expect(again().modeNotice).toEqual({ kind: 'late', mode: 'full' })
    })

    it('is still told when the gate went away and came back', async () => {
      read.mockResolvedValue(base)
      const get = await mount()
      set.mockRejectedValueOnce(noAnswer)
      read.mockRejectedValueOnce(new Error('away'))
      await act(async () => void get().setMode('full'))
      await setEnabled(false)
      await later(20_000)
      await setEnabled(true)
      expect(get().loaded).toBe(true)
      expect(get().settings.mode).toBe('manual')
      expect(get().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
    })

    it.each([
      ['it was stored meanwhile', 20_000, () => read.mockResolvedValue(full)],
      ['nobody watches any more', 400_000, () => {}],
    ])('is not told after the gate was away when %s', async (_, away, then) => {
      const get = await pickFull()
      await setEnabled(false)
      await later(away)
      then()
      await setEnabled(true)
      expect(get().loaded).toBe(true)
      expect(get().modeNotice).toBeNull()
    })

    it('is not told any more once it was refused in the chat of before', async () => {
      read.mockResolvedValue(base)
      const get = await mount()
      let refuse: (error: unknown) => void = () => {}
      set.mockReturnValueOnce(
        new Promise((_, reject) => {
          refuse = reject
        }),
      )
      await act(async () => void get().setMode('full'))
      await act(async () => mounted?.unmount())
      const again = await mount()
      expect(again().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
      await act(async () => refuse(new Error('no')))
      await later(10_000)
      expect(again().modeNotice).toBeNull()
    })

    it('is watched for five minutes more after a gate that hung', async () => {
      const get = await pickFull()
      read.mockRejectedValue(noAnswer)
      for (let s = 0; s < 400; s += 10) await later(10_000)
      expect(get().loaded).toBe(false)
      read.mockResolvedValue(base)
      await later(10_000)
      expect(get().settings.mode).toBe('manual')
      expect(get().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
      await later(100_000)
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().settings.mode).toBe('full')
      expect(get().modeNotice).toEqual({ kind: 'late', mode: 'full' })
    })

    it('is told again when the chat is opened again, until it is known', async () => {
      await pickFull()
      await act(async () => mounted?.unmount())
      const again = await mount()
      expect(again().modeNotice).toEqual({ kind: 'unanswered', asked: 'full' })
      read.mockResolvedValue(full)
      await later(10_000)
      expect(again().modeNotice).toEqual({ kind: 'late', mode: 'full' })
      set.mockResolvedValueOnce(base)
      read.mockResolvedValue(base)
      await act(async () => again().setMode('manual'))
      await act(async () => mounted?.unmount())
      const last = await mount()
      expect(last().settings.mode).toBe('manual')
      expect(last().modeNotice).toBeNull()
    })

    it('is not called late when the first answer in a chat already has it', async () => {
      await pickFull()
      await act(async () => mounted?.unmount())
      read.mockRejectedValue(new Error('away'))
      const get = await mount()
      await later(9_000)
      expect(get().loaded).toBe(false)
      read.mockResolvedValue(full)
      // In steps, so that each answer is on the screen before the next.
      for (let s = 0; s < 20; s += 1) await later(1_000)
      expect(get().settings.mode).toBe('full')
      expect(get().loaded).toBe(true)
      expect(get().modeNotice).toBeNull()
    })

    it('shows none after a read that failed, and is watched until one is answered', async () => {
      const get = await pickFull()
      read.mockRejectedValue(new Error('away'))
      await later(10_000)
      expect(get().loaded).toBe(false)
      await later(400_000)
      expect(get().loaded).toBe(false)
      read.mockResolvedValue(full)
      await later(10_000)
      expect(get().loaded).toBe(true)
      expect(get().settings.mode).toBe('full')
      await later(310_000)
      const asked = read.mock.calls.length
      await later(60_000)
      expect(read.mock.calls.length).toBe(asked)
    })

    it('leaves a pick alone that is on its way', async () => {
      const get = await pickFull()
      let answer: (settings: ApprovalSettings) => void = () => {}
      set.mockReturnValueOnce(
        new Promise((resolve) => {
          answer = resolve
        }),
      )
      await act(async () => void get().setMode('auto'))
      await later(10_000)
      expect(get().settings.mode).toBe('auto')
      await act(async () => answer({ ...base, mode: 'auto' }))
      expect(get().settings.mode).toBe('auto')
    })

    it('is watched for five minutes, and not in a chat that is closed', async () => {
      const get = await pickFull()
      await later(310_000)
      expect(get().modeNotice).toBeNull()
      const asked = read.mock.calls.length
      await later(60_000)
      expect(read.mock.calls.length).toBe(asked)

      await act(async () => mounted?.unmount())
      await pickFull()
      await act(async () => mounted?.unmount())
      const before = read.mock.calls.length
      await later(60_000)
      expect(read.mock.calls.length).toBe(before)
    })
  })
})
