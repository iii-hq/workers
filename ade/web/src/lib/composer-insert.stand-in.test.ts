import { expect, it, vi } from 'vitest'
import {
  attachToComposer,
  composerTarget,
  insertIntoComposer,
  markComposerUsed,
  onComposerAttach,
  onComposerInsert,
  registerComposer,
  standInForComposer,
} from './composer-insert'

it('takes what is handed to one composer, and holds nothing back for the next', async () => {
  const [insert, attach, other] = [
    vi.fn(({ text }: { text: string }) => text !== 'left'),
    vi.fn(() => true),
    vi.fn(),
  ]
  registerComposer('a')
  registerComposer('b')
  onComposerInsert(other, 'b')
  onComposerAttach(other, 'b')
  const end = standInForComposer('a', { insert, attach })
  const file = new File(['x'], 'plan.txt')

  // Nothing of composer `a` listens yet: its own bus would buffer these.
  insertIntoComposer('x', { composerId: 'a', inline: true })
  attachToComposer([file], 'a')
  expect(insert).toHaveBeenCalledExactlyOnceWith({
    text: 'x',
    inline: true,
    submit: false,
  })
  expect(attach).toHaveBeenCalledExactlyOnceWith([file])

  const bus = vi.fn()
  onComposerInsert(bus, 'a')
  insertIntoComposer('left', { composerId: 'a' })
  expect(bus).toHaveBeenCalledTimes(1)
  insert.mockClear()

  end()
  const back = vi.fn()
  onComposerInsert(back, 'a')
  await Promise.resolve()
  expect(back).not.toHaveBeenCalled()
  insertIntoComposer('y', { composerId: 'a' })
  expect(back).toHaveBeenCalledTimes(1)
  expect(insert).not.toHaveBeenCalled()
  expect(other).not.toHaveBeenCalled()
})

it('a chat that replaces its composer is still the one used last', () => {
  const end = registerComposer('used')
  registerComposer('idle')
  markComposerUsed('used')
  end()
  registerComposer('used')
  expect(composerTarget()).toBe('used')
})
