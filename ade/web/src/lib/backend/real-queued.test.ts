import { expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

it('reads which chat queued a message, and says so of a sender it does not know', async () => {
  const row = (entry_id: string, sender?: unknown) => ({
    id: entry_id,
    session_id: 's',
    entry_id,
    message: { role: 'user', content: [{ type: 'text', text: 'Go on' }] },
    channel: 'direct',
    queued_at: 1,
    ...(sender === undefined ? {} : { sender }),
  })
  const call = vi.fn(async () => ({
    queued: [
      row('e_1', { kind: 'session', session_id: 's_1', title: 'Fix login' }),
      row('e_2', { kind: 'session', session_id: 's_2' }),
      row('e_3', { kind: 'guest', name: 'x' }),
      row('e_4'),
    ],
  }))
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  const rows = await realBackend.listQueued?.('s')
  expect(rows?.map((r) => r.sender)).toEqual([
    { kind: 'session', sessionId: 's_1', title: 'Fix login' },
    { kind: 'session', sessionId: 's_2' },
    { kind: 'unknown' },
    undefined,
  ])
})
