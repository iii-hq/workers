// @vitest-environment jsdom
import { beforeEach, expect, it } from 'vitest'
import type { Attachment, Conversation } from '@/types/chat'
import {
  filesWithNext,
  forgetPageForTests,
  holdMessage,
  takeWhole,
} from './held-message'

const file = (id: string, offset?: number) =>
  ({ id, name: id, size: 1, type: 'text/plain', offset }) as Attachment
const text = 'Compare with '
beforeEach(() => {
  sessionStorage.clear()
  forgetPageForTests()
  holdMessage({ id: 'c' } as Conversation, text, [file('a', 8), file('b', 13)])
})

it('is the message as it was sent, with its files in their places', () => {
  // The composer gives them back in no order, and without a place.
  expect(takeWhole('c', text, [file('b'), file('a')])).toEqual({
    message: { text, attachments: [file('a', 8), file('b', 13)] },
    rest: { text: '', attachments: [] },
  })
})

it('leaves what was written behind it, and its files, in the composer', () => {
  const typed = `${text}\n\nand hur`
  const found = [file('a'), file('b'), file('new', typed.length)]
  expect(takeWhole('c', typed, found)?.rest).toEqual({
    text: 'and hur',
    attachments: [file('new', 7)],
  })
})

it('is none once the message itself or a file of it was changed', () => {
  const both = [file('a'), file('b')]
  expect(takeWhole('c', `${text}more`, both)).toBeNull()
  expect(takeWhole('c', text, [file('a')])).toBeNull()
  expect(takeWhole('another', text, both)).toBeNull()
})

it('keeps the files of the next message behind those of the one that was stopped', () => {
  const next = { ...file('n'), offset: 3 }
  const first = { text: 'Go', files: [{ ...file('a'), offset: 2 }] }
  const now = { text: 'Go\n\nand this', files: [next] }
  const all = filesWithNext(first, now)
  expect(all.map(({ id, offset }) => [id, offset])).toEqual([
    ['a', 2],
    ['n', 7],
  ])
  // Nothing was typed for it, or it is there already.
  expect(filesWithNext(first, { text: 'Go', files: [next] })[1].offset).toBe(3)
  expect(filesWithNext(first, { ...now, files: all }).map((a) => a.id)).toEqual(
    ['a', 'n'],
  )
})
