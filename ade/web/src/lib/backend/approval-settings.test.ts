import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  approveAlways,
  getApprovalSettings,
  onApprovalSettingsChanged,
  setApprovalMode,
} from './approval-settings'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()

beforeEach(() => {
  call.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
})

describe('a gate that hangs', () => {
  it('is given up soon, for a read and for a change of the mode', async () => {
    call.mockResolvedValue({})
    await getApprovalSettings('s1')
    expect(call).toHaveBeenLastCalledWith(
      'approval::get-settings',
      { session_id: 's1' },
      { timeoutMs: 10_000 },
    )
    await setApprovalMode('s1', 'auto')
    expect(call).toHaveBeenLastCalledWith(
      'approval::set-mode',
      { session_id: 's1', mode: 'auto' },
      { timeoutMs: 15_000 },
    )
  })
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

describe('onApprovalSettingsChanged', () => {
  it('drops both listeners when observation fails so setup can retry', async () => {
    const off = vi.fn()
    vi.mocked(getIiiClient).mockResolvedValue({
      browserId: 'b1',
      on: () => off,
      addConnectionStateListener: () => off,
      observe: () => {
        throw new Error('disconnected')
      },
    } as never)
    await expect(onApprovalSettingsChanged('s1', vi.fn())).rejects.toThrow(
      'disconnected',
    )
    expect(off).toHaveBeenCalledTimes(2)
  })

  it('says so on the event of its session and after a reconnect, until it is left', async () => {
    let event: (payload: unknown) => void = () => {}
    let connection: (state: string) => void = () => {}
    const off = vi.fn()
    const observe = vi.fn(() => off)
    vi.mocked(getIiiClient).mockResolvedValue({
      browserId: 'b1',
      on: (_: string, handler: typeof event) => {
        event = handler
        return off
      },
      observe,
      addConnectionStateListener: (listener: typeof connection) => {
        connection = listener
        return off
      },
    } as never)
    const changed = vi.fn()
    const leave = await onApprovalSettingsChanged('s1', changed)
    expect(observe).toHaveBeenCalledWith(
      {
        function_id: 'approval::on-settings-changed',
        filters: { 'input.session_id': { $eq: 's1' } },
      },
      'iii::console::approval_settings_changed::b1',
    )
    event({ session_id: 's1', event_id: 'one', changed_at: 1 })
    expect(changed).toHaveBeenCalledTimes(1)
    event({ session_id: 'other', event_id: 'two', changed_at: 1 })
    connection('disconnected')
    expect(changed).toHaveBeenCalledTimes(1)
    connection('connected')
    expect(changed).toHaveBeenCalledTimes(2)
    leave()
    expect(off).toHaveBeenCalledTimes(3)
  })
})
