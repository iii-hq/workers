import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

describe('reading the checklist', () => {
  const call = vi.fn()
  const read = () => realBackend.checklist?.('s')
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('keeps well-formed steps and drops the rest', async () => {
    call.mockResolvedValue({
      todo: {
        updated_at_ms: 42,
        items: [
          { label: 'A', status: 'in_progress', group: 'G', detail: 'd' },
          { label: 'B', status: 'pending', group: '', detail: 7 },
          { label: '', status: 'pending' },
          { label: 'C', status: 'blocked' },
          null,
        ],
      },
    })
    await expect(read()).resolves.toEqual({
      updatedAt: 42,
      items: [
        { label: 'A', status: 'in_progress', group: 'G', detail: 'd' },
        { label: 'B', status: 'pending' },
      ],
    })
    expect(call).toHaveBeenCalledWith('harness::status', {
      session_id: 's',
      verbose: true,
    })
  })

  it('is null without a list, with no surviving step, or on an error', async () => {
    call.mockResolvedValueOnce({ session_id: 's' })
    await expect(read()).resolves.toBeNull()
    call.mockResolvedValueOnce({ todo: { items: [{ label: 'x' }] } })
    await expect(read()).resolves.toBeNull()
    call.mockRejectedValueOnce(new Error('down'))
    await expect(read()).resolves.toBeNull()
  })
})
