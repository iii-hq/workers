// @vitest-environment jsdom
import { beforeEach, expect, it } from 'vitest'
import { loadDraftText, saveDraftText } from './storage'

beforeEach(() => localStorage.clear())

it('forgets an emptied draft, unless its words went elsewhere', () => {
  saveDraftText('a', 'words')
  saveDraftText('b', 'others')
  saveDraftText('a', '')
  expect(loadDraftText('a')).toBeUndefined()
  // Opened with a text of its own, it would come back with that.
  saveDraftText('a', '', { keepEmpty: true })
  expect(loadDraftText('a')).toBe('')
  expect(loadDraftText('b')).toBe('others')
})
