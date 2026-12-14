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

  it('is null without a list or with no surviving step', async () => {
    for (const reply of [
      { session_id: 's' },
      { todo: null },
      { todo: { items: 'x' } },
      { todo: { items: [{ label: 'x' }] } },
    ]) {
      call.mockResolvedValueOnce(reply)
      await expect(read()).resolves.toBeNull()
    }
  })

  it('rejects when the read fails, so the view keeps its list', async () => {
    call.mockRejectedValueOnce(new Error('down'))
    await expect(read()).rejects.toThrow('down')
  })
})
