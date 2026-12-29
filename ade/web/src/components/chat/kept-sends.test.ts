import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  type KeptMessage,
  keepEdit,
  type OutboxStore,
  setOutboxStoreForTests,
} from '@/lib/outbox'
import {
  askWhetherArrived,
  cameBack,
  composerEmptied,
  editIsOver,
  editWentToDraft,
} from './kept-sends'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

const copy = () => ({ open: true, done: vi.fn() })

it('a copy goes once the draft is saved whole', async () => {
  const kept = copy()
  const save = vi.fn().mockRejectedValueOnce(new Error('down'))
  save.mockResolvedValueOnce(false).mockResolvedValue(true)
  void cameBack('s-1', kept, save)
  await vi.advanceTimersByTimeAsync(499)
  expect(kept.done).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(501)
  expect(kept.done).toHaveBeenCalledOnce()
})

// Prevents: a message that comes back after a reload although it was sent since.
it('one whose draft was never saved goes when the composer is empty', async () => {
  const [kept, other] = [copy(), copy()]
  void cameBack('s-1', kept, async () => false)
  void cameBack('s-2', other, async () => false)
  await vi.advanceTimersByTimeAsync(60_000)
  composerEmptied('s-1')
  expect(kept.done).toHaveBeenCalledOnce()
  expect(other.done).not.toHaveBeenCalled()
})

it('a send that ended without a word is asked for, and kept until it is there', async () => {
  const kept = copy()
  const arrived = vi.fn().mockResolvedValueOnce(undefined)
  arrived.mockResolvedValueOnce(false).mockResolvedValue(true)
  void askWhetherArrived(kept, arrived)
  await vi.advanceTimersByTimeAsync(13_000)
  expect(kept.done).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(30_000)
  expect(kept.done).toHaveBeenCalledOnce()
})

// Prevents: an edit that comes back after every reload although it was sent since.
it.each(['before', 'after'])(
  'an edit in the composer is kept until that is saved, when its end is told %s it',
  async (told) => {
    const rows = new Map<string, KeptMessage>()
    const store: Partial<OutboxStore> = {
      put: async (message) => void rows.set(message.id, message),
      remove: async (id) => void rows.delete(id),
    }
    setOutboxStoreForTests(store as OutboxStore)
    const edit = { text: 'And the pears', attachments: [] }
    let saves = false
    keepEdit('s-1', 'e_9', edit)
    if (told === 'before') editIsOver('e_9')
    editWentToDraft('s-1', 'e_9', edit, async () => saves)
    if (told === 'after') editIsOver('e_9')
    await vi.advanceTimersByTimeAsync(400)
    expect(rows.size).toBe(1)
    saves = true
    await vi.advanceTimersByTimeAsync(600)
    expect(rows.size).toBe(0)
    // The next edit of the same message ends as any other.
    keepEdit('s-1', 'e_9', edit)
    editIsOver('e_9')
    await vi.advanceTimersByTimeAsync(1)
    expect(rows.size).toBe(0)
    setOutboxStoreForTests(null)
  },
)
