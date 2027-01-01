import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  type ApprovalSettings,
  approveAlways,
  PartialRemoval,
  removeApprovedAlways,
} from './approval-settings'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()

beforeEach(() => {
  call.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
})

describe('approveAlways', () => {
  it('sends the namespace and keeps it on returned entries', async () => {
    call.mockResolvedValue({
      settings: {
        approved_always: [
          {
            namespace: 'laptop',
            function_id: 'shell::exec',
            granted_at: 1,
            granted_by: 'user_click',
          },
        ],
      },
    })
    const s = await approveAlways('s1', 'shell::exec', 'laptop')
    expect(call).toHaveBeenCalledWith('approval::approve-always', {
      session_id: 's1',
      function_id: 'shell::exec',
      namespace: 'laptop',
    })
    expect(s.approved_always[0].namespace).toBe('laptop')
  })

  it('omits namespace when the call has none', async () => {
    call.mockResolvedValue({ settings: {} })
    await approveAlways('s1', 'shell::exec')
    expect(call).toHaveBeenCalledWith('approval::approve-always', {
      session_id: 's1',
      function_id: 'shell::exec',
    })
  })
})

describe('removeApprovedAlways', () => {
  /** The gate's own rules for one chat's record. */
  const gate = (start: Omit<ApprovalSettings, 'mode_set_at'>) => {
    const entry = (function_id: unknown, namespace: unknown) => ({
      function_id: String(function_id),
      ...(namespace ? { namespace: String(namespace) } : {}),
      granted_at: 1,
      granted_by: 'user_click' as const,
    })
    const defaults: typeof start = {
      mode: 'auto',
      always_allow: [entry('coder::search', null)],
      approved_always: [],
    }
    const state = { record: structuredClone(start), failAt: '' }
    call.mockImplementation(async (id: string, input: Row) => {
      if (id === state.failAt) throw new Error('the gate is away')
      const { record } = state
      const { function_id, namespace } = input
      const others = (rows: typeof record.always_allow) =>
        rows.filter(
          (row) =>
            row.function_id !== function_id ||
            (row.namespace ?? undefined) !== namespace,
        )
      if (id === 'approval::clear-settings')
        state.record = structuredClone(defaults)
      if (id === 'approval::set-mode') record.mode = input.mode as 'manual'
      if (id === 'approval::let-through') record.limits_ask = true
      if (id === 'approval::add-always-allow')
        record.always_allow.push(entry(function_id, namespace))
      if (id === 'approval::remove-always-allow')
        record.always_allow = others(record.always_allow)
      if (id === 'approval::approve-always')
        record.approved_always.push(entry(function_id, namespace))
      return { settings: structuredClone(state.record) }
    })
    return { state, entry }
  }
  type Row = Record<string, unknown>

  const start = () => {
    const { state, entry } = gate({
      mode: 'full',
      always_allow: [],
      approved_always: [],
      limits_ask: true,
    })
    state.record.always_allow = [entry('web::fetch', null)]
    state.record.approved_always = [
      entry('shell::exec', null),
      entry('shell::exec', 'laptop'),
      entry('notes::add', null),
    ]
    return state
  }

  it('takes one grant out and leaves the rest as it was', async () => {
    const state = start()
    const before = structuredClone(state.record)
    const now = await removeApprovedAlways('s1', {
      function_id: 'shell::exec',
      namespace: 'laptop',
    })
    expect(state.record).toEqual({
      ...before,
      approved_always: [before.approved_always[0], before.approved_always[2]],
    })
    expect(now).toMatchObject(state.record)
  })

  it('has the chat ask for everything until the rest is back', async () => {
    const state = start()
    const modes: string[] = []
    const gateCall = call.getMockImplementation()
    call.mockImplementation(async (id: string, input: Row) => {
      const reply = await gateCall?.(id, input)
      if (id !== 'approval::get-settings') modes.push(state.record.mode)
      return reply
    })
    await removeApprovedAlways('s1', { function_id: 'shell::exec' })
    // The record is gone for one call, and the deployment's default counts.
    expect(modes[0]).toBe('auto')
    expect(new Set(modes.slice(1, -1))).toEqual(new Set(['manual']))
    expect(modes.at(-1)).toBe('full')
  })

  it('leaves the chat asking when it stops half way', async () => {
    const state = start()
    state.failAt = 'approval::approve-always'
    const failed = await removeApprovedAlways('s1', {
      function_id: 'shell::exec',
    }).catch((error) => error)
    expect(failed).toBeInstanceOf(PartialRemoval)
    expect(failed.settings.mode).toBe('manual')
    expect(state.record.approved_always).toEqual([])
  })

  it('writes nothing for a grant that is not there', async () => {
    start()
    await removeApprovedAlways('s1', { function_id: 'web::crawl' })
    expect(call.mock.calls.map(([id]) => id)).toEqual([
      'approval::get-settings',
    ])
  })
})
