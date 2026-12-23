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
      list: {
        items: [
          { label: 'A', status: 'in_progress', group: 'G', detail: 'd' },
          { label: 'B', status: 'pending' },
        ],
      },
      finished: [],
    })
    expect(call).toHaveBeenCalledWith('harness::status', {
      session_id: 's',
      verbose: true,
    })
  })

  it('has no list without one or with no surviving step', async () => {
    for (const reply of [
      { session_id: 's' },
      { todo: null },
      { todo: { items: 'x' } },
      { todo: { items: [{ label: 'x' }] } },
    ]) {
      call.mockResolvedValueOnce(reply)
      await expect(read()).resolves.toEqual({ list: null, finished: [] })
    }
  })

  it('reads the finished lists newest first and skips malformed ones', async () => {
    const done = { label: 'D', status: 'completed' }
    call.mockResolvedValue({
      todo: {
        updated_at_ms: 42,
        items: [],
        finished: [
          { items: [done], finished_at_ms: 10 },
          { items: [{ label: '' }], finished_at_ms: 11 },
          { items: [done] },
          { items: 'x', finished_at_ms: 12 },
          null,
          {
            items: [done, { ...done, label: 'E', group: 'G' }],
            finished_at_ms: 20,
          },
        ],
      },
    })
    await expect(read()).resolves.toEqual({
      list: null,
      finished: [
        {
          items: [
            { label: 'D', status: 'completed' },
            { label: 'E', status: 'completed', group: 'G' },
          ],
          finishedAt: 20,
        },
        { items: [{ label: 'D', status: 'completed' }], finishedAt: 10 },
      ],
    })
  })

  it('treats a finished field that is not a list as none', async () => {
    call.mockResolvedValue({
      todo: { items: [{ label: 'A', status: 'pending' }], finished: {} },
    })
    await expect(read()).resolves.toEqual({
      list: { items: [{ label: 'A', status: 'pending' }] },
      finished: [],
    })
  })

  it('rejects when the read fails, so the view keeps its list', async () => {
    call.mockRejectedValueOnce(new Error('down'))
    await expect(read()).rejects.toThrow('down')
  })
})
