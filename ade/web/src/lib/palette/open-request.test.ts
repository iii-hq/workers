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

it('begins at a source, and keeps the chat when another is asked for', () => {
  const page = 'add-project'
  const atGitHub = palettePageAfter(null, {
    page,
    source: 'github',
    chatId: 'a',
  })
  expect(atGitHub).toEqual({ page, source: 'github', chatId: 'a' })
  expect(palettePageAfter(atGitHub, { page })).toBe(atGitHub)
  expect(palettePageAfter(atGitHub, { page, source: 'github' })).toBe(atGitHub)
  expect(palettePageAfter(atGitHub, { page, source: 'url' })).toEqual({
    page,
    source: 'url',
    chatId: 'a',
  })
})
