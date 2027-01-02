import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  addAlwaysAllow,
  approvalGateListed,
  getApprovalSettings,
  type PermissionMode,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import {
  approvalModeSettled,
  approvalStateOf,
  changeAllowlist,
  dismissRefusedPick,
  GATE_ANSWERS_MS,
  pickApprovalMode,
  readApprovalMode,
  resetApprovalModesForTests,
  watchApprovalState,
} from './approval-mode'

vi.mock('@/lib/backend/approval-gate-config', () => ({
  loadApprovalGateDefaults: vi.fn(),
}))
vi.mock('@/lib/backend/approval-settings', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-settings')>()),
  getApprovalSettings: vi.fn(),
  setApprovalMode: vi.fn(),
  addAlwaysAllow: vi.fn(),
  approvalGateListed: vi.fn(),
}))

/** The gate: one record, and answers that can be held back. */
let record: ApprovalSettings
let hold: ((go: () => void) => void) | null
const calls: string[] = []
function gate<T>(name: string, work: () => T): Promise<T> {
  calls.push(name)
  return new Promise((resolve) => {
    const go = () => resolve(work())
    if (hold) hold(go)
    else go()
  })
}
const set = (change: Partial<ApprovalSettings>) => {
  record = { ...record, mode_set_at: 1, ...change }
  return record
}
const answers = async () => {
  for (let i = 0; i < 40; i++) await Promise.resolve()
}
const outcome = (settled: Promise<void> | null) =>
  settled === null
    ? Promise.resolve('holds')
    : settled.then(
        () => 'goes',
        (err: Error) => err.message,
      )
const shown = () => {
  const { settings, status } = approvalStateOf('s')
  return status === 'known' ? settings.mode : status
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.spyOn(console, 'error').mockImplementation(() => {})
  resetApprovalModesForTests()
  calls.length = 0
  hold = null
  record = {
    mode: 'manual',
    always_allow: [],
    approved_always: [],
    mode_set_at: 1,
  }
  vi.mocked(getApprovalSettings).mockImplementation(() =>
    gate('get', () => record),
  )
  vi.mocked(setApprovalMode).mockImplementation((_id, mode: PermissionMode) =>
    gate(`set ${mode}`, () => set({ mode })),
  )
  vi.mocked(addAlwaysAllow).mockImplementation((_id, id) =>
    gate(`allow ${id}`, () => set({})),
  )
  vi.mocked(approvalGateListed).mockResolvedValue(true)
  vi.mocked(loadApprovalGateDefaults).mockResolvedValue({
    defaultMode: 'full',
    allowlist: ['shell::ls'],
    hasGate: true,
    functionPolicy: {} as never,
  })
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('what is shown, and what a message waits for', () => {
  it('names no mode until it is read; a message waits that long', async () => {
    record = { ...record, mode: 'full' }
    let go = () => {}
    hold = (answer) => (go = answer)
    watchApprovalState('s', () => {})
    expect(shown()).toBe('reading')
    const sent = outcome(approvalModeSettled('s'))
    await answers()
    hold = null
    go()
    expect(await sent).toBe('goes')
    expect(shown()).toBe('full')
    expect(approvalModeSettled('s')).toBeNull()
  })

  it('never shows a mode that could not be read, and the next message asks again', async () => {
    vi.mocked(getApprovalSettings).mockRejectedValueOnce(new Error('away'))
    watchApprovalState('s', () => {})
    await answers()
    expect(shown()).toBe('unread')
    vi.mocked(getApprovalSettings).mockRejectedValueOnce(
      new Error('still away'),
    )
    expect(await outcome(approvalModeSettled('s'))).toBe('still away')
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(shown()).toBe('manual')
  })

  it('asks once more when a read from before the message fails', async () => {
    let fail = () => {}
    vi.mocked(getApprovalSettings).mockReturnValueOnce(
      new Promise((_, reject) => (fail = () => reject(new Error('away')))),
    )
    watchApprovalState('s', () => {})
    await answers()
    const sent = outcome(approvalModeSettled('s'))
    fail()
    expect(await sent).toBe('goes')
    expect(shown()).toBe('manual')
  })

  it('keeps every message that waits until the mode is known', async () => {
    const reads: ((err?: Error) => void)[] = []
    vi.mocked(getApprovalSettings).mockImplementation(
      () =>
        new Promise((resolve, reject) =>
          reads.push((err) => (err ? reject(err) : resolve(record))),
        ),
    )
    watchApprovalState('s', () => {})
    await answers()
    const gone = vi.fn()
    const sent = [1, 2].map(() => outcome(approvalModeSettled('s')).then(gone))
    reads[0]?.(new Error('away'))
    await answers()
    expect(reads).toHaveLength(2)
    expect(gone).not.toHaveBeenCalled()
    reads[1]?.()
    await Promise.all(sent)
    expect(gone.mock.calls).toEqual([['goes'], ['goes']])
  })

  it('sends neither of two messages when the mode stays unknown', async () => {
    const reads: (() => void)[] = []
    vi.mocked(getApprovalSettings).mockImplementation(
      () =>
        new Promise((_, reject) =>
          reads.push(() => reject(new Error(`away ${reads.length}`))),
        ),
    )
    watchApprovalState('s', () => {})
    await answers()
    reads[0]?.()
    await answers()
    expect(shown()).toBe('unread')
    // The first one has it read, the second comes while that is under way.
    const sent = [1, 2].map(() => outcome(approvalModeSettled('s')))
    await answers()
    reads[1]?.()
    await answers()
    reads[2]?.()
    expect(await Promise.all(sent)).toEqual(['away 2', 'away 3'])
  })

  it('lets a message go with a gate too old to keep a mode per chat', async () => {
    vi.mocked(getApprovalSettings).mockRejectedValue({
      code: 'function_not_found',
      message: 'no such function',
    })
    watchApprovalState('s', () => {})
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(shown()).toBe('none')
    // It may only have been starting: the next message asks again.
    record = { ...record, mode: 'full' }
    vi.mocked(getApprovalSettings).mockImplementation(async () => record)
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(shown()).toBe('full')
    expect(approvalModeSettled('s')).toBeNull()
  })

  it('sends nothing when the gate is gone before it was asked', async () => {
    const gone = 'still starting, or went away'
    vi.mocked(getApprovalSettings).mockRejectedValue({
      code: 'function_not_found',
      message: 'no such function',
    })
    for (const listed of [
      async () => false,
      async () => Promise.reject(new Error('no answer')),
    ]) {
      resetApprovalModesForTests()
      vi.mocked(approvalGateListed).mockImplementation(listed)
      expect(await outcome(approvalModeSettled('s'))).toContain(gone)
    }
  })

  it('sends nothing when a gate that kept a mode starts again', async () => {
    watchApprovalState('s', () => {})
    await answers()
    expect(shown()).toBe('manual')
    vi.mocked(getApprovalSettings).mockRejectedValue({
      code: 'function_not_found',
      message: 'no such function',
    })
    void readApprovalMode('s').catch(() => {})
    expect(await outcome(approvalModeSettled('s'))).toContain('went away')
    expect(shown()).toBe('unread')
    // Nor in a chat that was not open before.
    expect(await outcome(approvalModeSettled('new'))).toContain('went away')
  })

  it('ends the wait for a silent gate, once for all that is under way', async () => {
    watchApprovalState('s', () => {})
    await answers()
    hold = () => {}
    void pickApprovalMode('s', 'auto')
    void pickApprovalMode('s', 'manual')
    const sent = outcome(approvalModeSettled('s'))
    await vi.advanceTimersByTimeAsync(GATE_ANSWERS_MS)
    expect(await sent).toBe('the approval gate does not answer')
  })

  it('waits for what is still picked meanwhile, and goes under the last', async () => {
    watchApprovalState('s', () => {})
    await answers()
    const held: (() => void)[] = []
    hold = (go) => held.push(go)
    void pickApprovalMode('s', 'auto')
    const sent = vi.fn()
    void approvalModeSettled('s')?.then(sent)
    void pickApprovalMode('s', 'manual')
    expect(shown()).toBe('manual')
    await answers()
    // One after the other: the second is not even asked yet.
    expect(calls.slice(1)).toEqual(['set auto'])
    held.shift()?.()
    await answers()
    expect(sent).not.toHaveBeenCalled()
    held.shift()?.()
    await answers()
    expect(sent).toHaveBeenCalledOnce()
    expect(record.mode).toBe('manual')
  })

  it('sends nothing when the last pick was not taken, and shows what holds', async () => {
    record = { ...record, mode: 'full' }
    watchApprovalState('s', () => {})
    await answers()
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('refused'))
    void pickApprovalMode('s', 'manual').catch(() => {})
    expect(await outcome(approvalModeSettled('s'))).toBe('refused')
    expect(shown()).toBe('full')
    // Once it is shown, a message is one for the mode that holds.
    expect(approvalModeSettled('s')).toBeNull()
    // One that failed before a later one was taken holds nobody back.
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('refused'))
    void pickApprovalMode('s', 'auto').catch(() => {})
    void pickApprovalMode('s', 'manual')
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(shown()).toBe('manual')
  })
})

describe('a pick that was not taken', () => {
  it('still counts for a message that is sent while the mode is read again', async () => {
    record = { ...record, mode: 'full' }
    watchApprovalState('s', () => {})
    await answers()
    let go = () => {}
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('refused'))
    hold = (answer) => (go = answer)
    void pickApprovalMode('s', 'manual').catch(() => {})
    await answers()
    // The person has seen no mode since the one they picked.
    expect(shown()).toBe('reading')
    const sent = outcome(approvalModeSettled('s'))
    hold = null
    go()
    expect(await sent).toBe('refused')
    expect(shown()).toBe('full')
    expect(await outcome(approvalModeSettled('s'))).toBe('holds')
  })
})

describe('a pick that was not taken, with more asked behind it', () => {
  it('counts until an answer of the gate is shown', async () => {
    record = { ...record, mode: 'full' }
    watchApprovalState('s', () => {})
    await answers()
    let go = () => {}
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('refused'))
    void pickApprovalMode('s', 'manual').catch(() => {})
    void changeAllowlist(
      's',
      (s) => s,
      () => new Promise((resolve) => (go = () => resolve(record))),
    )
    await answers()
    // The pick has failed, and is still what the person sees.
    expect(shown()).toBe('manual')
    const sent = outcome(approvalModeSettled('s'))
    go()
    expect(await sent).toBe('refused')
    expect(shown()).toBe('full')
    expect(await outcome(approvalModeSettled('s'))).toBe('holds')
  })
})

describe('why a pick was not taken', () => {
  const refused = () => approvalStateOf('s').refused
  const refuseNext = () =>
    vi.mocked(setApprovalMode).mockRejectedValueOnce(new Error('not today'))
  const pick = (mode: PermissionMode) =>
    pickApprovalMode('s', mode).catch(() => {})
  beforeEach(async () => {
    watchApprovalState('s', () => {})
    await answers()
  })

  it('is kept until it is read away or another mode is picked', async () => {
    refuseNext()
    await pick('auto')
    await answers()
    expect(shown()).toBe('manual')
    expect(refused()).toEqual({ mode: 'auto', reason: 'not today' })
    dismissRefusedPick('s')
    expect(refused()).toBeUndefined()
    refuseNext()
    await pick('auto')
    void pick('full')
    expect(refused()).toBeUndefined()
    await answers()
    expect(shown()).toBe('full')
  })

  it('is no news when a later pick was taken, or the gate has it after all', async () => {
    refuseNext()
    void pick('auto')
    void pick('full')
    await answers()
    expect(refused()).toBeUndefined()
    vi.mocked(setApprovalMode).mockImplementationOnce(async (_id, mode) => {
      set({ mode })
      throw new Error('no answer')
    })
    const seen: unknown[] = []
    watchApprovalState('s', () => seen.push(refused()))
    await pick('auto')
    await answers()
    expect(seen).toContainEqual({ mode: 'auto', reason: 'no answer' })
    expect(shown()).toBe('auto')
    expect(refused()).toBeUndefined()
  })

  it('is over once any answer names the mode, and does not come back', async () => {
    vi.mocked(setApprovalMode).mockImplementationOnce(async (_id, mode) => {
      set({ mode })
      throw new Error('no answer')
    })
    void pick('auto')
    // Asked before the pick failed, so nothing is read for it.
    void changeAllowlist(
      's',
      (settings) => settings,
      async () => record,
    )
    await answers()
    expect(shown()).toBe('auto')
    expect(refused()).toBeUndefined()
    set({ mode: 'manual' })
    await readApprovalMode('s')
    expect(refused()).toBeUndefined()
  })

  it('is still there when the chat is opened again', async () => {
    const leave = watchApprovalState('closed', () => {})
    await answers()
    refuseNext()
    void pickApprovalMode('closed', 'auto').catch(() => {})
    leave()
    await answers()
    watchApprovalState('closed', () => {})
    await answers()
    expect(approvalStateOf('closed')).toMatchObject({
      settings: { mode: 'manual' },
      refused: { mode: 'auto', reason: 'not today' },
    })
  })
})

describe('what holds in the end', () => {
  it('gives a stored chat without a time nothing', async () => {
    record = { ...record, mode: 'auto', mode_set_at: 0, source: 'stored' }
    expect(await readApprovalMode('s')).toBe('auto')
    expect(calls).toEqual(['get'])
  })

  it('goes by the mode of the gate when the defaults cannot be read', async () => {
    record = { ...record, mode: 'auto', mode_set_at: 0, source: 'defaults' }
    vi.mocked(loadApprovalGateDefaults).mockRejectedValueOnce(new Error('away'))
    expect(await readApprovalMode('s')).toBe('auto')
    expect(calls).toEqual(['get'])
  })

  it('keeps a mode picked between the two questions', async () => {
    record = { ...record, mode_set_at: 0, source: 'defaults' }
    let go = () => {}
    hold = (answer) => {
      if (calls.length === 1) answer()
      else go = answer
    }
    watchApprovalState('s', () => {})
    await answers()
    expect(calls).toEqual(['get', 'get'])
    void pickApprovalMode('s', 'manual')
    hold = null
    go()
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect([record.mode, shown()]).toEqual(['manual', 'manual'])
  })

  it('does not seed a chat the gate wrote between the two reads', async () => {
    record = { ...record, mode_set_at: 0, source: 'defaults' }
    let go = () => {}
    hold = (answer) => {
      if (calls.length === 1) answer()
      else go = answer
    }
    watchApprovalState('s', () => {})
    await answers()
    expect(calls).toEqual(['get', 'get'])
    // A pick landed on the gate between the two reads.
    record = { ...record, mode: 'auto', mode_set_at: 1, source: 'stored' }
    hold = null
    go()
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(calls).toEqual(['get', 'get'])
    expect(shown()).toBe('auto')
  })

  it('gives a new chat the defaults, once', async () => {
    record = { ...record, mode_set_at: 0, source: 'defaults' }
    watchApprovalState('s', () => {})
    watchApprovalState('s', () => {})
    await answers()
    expect(calls).toEqual(['get', 'get', 'set full', 'allow shell::ls'])
    expect(shown()).toBe('full')
  })

  it('keeps a mode picked after a read that took too long, whatever that still sets', async () => {
    record = { ...record, mode_set_at: 0, source: 'defaults' }
    const held: (() => void)[] = []
    hold = (go) => held.push(go)
    watchApprovalState('s', () => {})
    await vi.advanceTimersByTimeAsync(GATE_ANSWERS_MS)
    expect(shown()).toBe('unread')
    void pickApprovalMode('s', 'manual')
    expect(shown()).toBe('manual')
    expect(approvalModeSettled('s')).not.toBeNull()
    // The connection is back: the old read sets its default first.
    hold = null
    held.shift()?.()
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect(calls).toEqual([
      'get',
      'get',
      'set full',
      'allow shell::ls',
      'set manual',
    ])
    expect([record.mode, shown()]).toEqual(['manual', 'manual'])
  })

  it('goes on for a chat that is left and opened again', async () => {
    const leave = watchApprovalState('s', () => {})
    await answers()
    const held: (() => void)[] = []
    hold = (go) => held.push(go)
    void pickApprovalMode('s', 'auto')
    void pickApprovalMode('s', 'full')
    await answers()
    leave()
    expect(shown()).toBe('reading')
    watchApprovalState('s', () => {})
    hold = null
    held.shift()?.()
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect([record.mode, shown()]).toEqual(['full', 'full'])
  })

  it('does not bring an old mode back when the allowlist was not changed', async () => {
    watchApprovalState('s', () => {})
    await answers()
    void changeAllowlist(
      's',
      (s) => s,
      () => Promise.reject(new Error('refused')),
    )
    void pickApprovalMode('s', 'full')
    expect(await outcome(approvalModeSettled('s'))).toBe('goes')
    expect([record.mode, shown()]).toEqual(['full', 'full'])
  })

  it('says what it read to whoever starts a chat without a view', async () => {
    record = { ...record, mode_set_at: 0, source: 'defaults' }
    expect(await readApprovalMode('s')).toBe('full')
  })
})
