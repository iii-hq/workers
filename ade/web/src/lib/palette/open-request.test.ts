import { expect, it } from 'vitest'
import { palettePageAfter } from './open-request'

it('keeps the chat a page was opened for when it is asked for again', () => {
  const forChat = palettePageAfter(null, { page: 'add-project', chatId: 'a' })
  expect(palettePageAfter(forChat, { page: 'add-project' })).toBe(forChat)
  expect(
    palettePageAfter(forChat, { page: 'add-project', chatId: 'b' }),
  ).toEqual({ page: 'add-project', chatId: 'b' })
  expect(palettePageAfter(null, { page: 'add-project' })).toEqual({
    page: 'add-project',
  })
  expect(palettePageAfter(forChat, { query: '#' })).toBeNull()
})
