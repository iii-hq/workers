import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  forgetEdit,
  type KeptMessage,
  keepEdit,
  type OutboxStore,
  setOutboxStoreForTests,
} from '@/lib/outbox'
import {
  askWhetherArrived,
  cameBack,
  composerEmptied,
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

it('a draft that waits for a file is noted to have the words, once', async () => {
  const kept = { ...copy(), inDraft: vi.fn() }
  void cameBack('s-1', kept, async (onWords) => {
    onWords()
    return false
  })
  await vi.advanceTimersByTimeAsync(5_000)
  expect(kept.inDraft).toHaveBeenCalledOnce()
  expect(kept.done).not.toHaveBeenCalled()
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

// Prevents: an edit that comes back after every reload although it was sent since, and one
// whose copy goes with that of the edit before it.
it('an edit in the composer is kept until that is saved, apart from the next one', async () => {
  const rows = new Map<string, KeptMessage>()
  const store: Partial<OutboxStore> = {
    put: async (message) => void rows.set(message.id, message),
    remove: async (id) => void rows.delete(id),
  }
  setOutboxStoreForTests(store as OutboxStore)
  const words = () => [...rows.values()].map((row) => row.text)
  let saves = false
  keepEdit('s-1', 'e_9', { text: 'And the pears', attachments: [] })
  // Its end is told before or after it went to the draft.
  forgetEdit('e_9')
  const pears = { text: 'And the pears', attachments: [] }
  editWentToDraft('s-1', 'e_9', pears, 'edit', async () => saves)
  forgetEdit('e_9')
  await vi.advanceTimersByTimeAsync(400)
  expect(words()).toEqual(['And the pears'])
  keepEdit('s-1', 'e_9', { text: 'And the figs', attachments: [] })
  saves = true
  await vi.advanceTimersByTimeAsync(600)
  expect(words()).toEqual(['And the figs'])
  forgetEdit('e_9')
  await vi.advanceTimersByTimeAsync(1)
  expect(rows.size).toBe(0)
  setOutboxStoreForTests(null)
})
