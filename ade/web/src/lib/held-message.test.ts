// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Attachment, Conversation } from '@/types/chat'
import {
  filesWithNext,
  forgetPageForTests,
  heldFiles,
  holdMessage,
  keepReturned,
  returnMessage,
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
afterEach(() => vi.unstubAllGlobals())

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

/** One store, and as much of it as a held message's files use. */
function stubStore(): void {
  const rows = new Map<string, unknown>()
  const ask = <T>(result: T) => {
    const request = { result, onsuccess: () => {} }
    queueMicrotask(() => request.onsuccess())
    return request
  }
  const store = {
    put: (row: unknown, key: string) => ask(void rows.set(key, row)),
    get: (key: string) => ask(rows.get(key)),
  }
  const transaction = () => ({ objectStore: () => store })
  vi.stubGlobal('indexedDB', {
    open: () => ask({ transaction, close: () => {} }),
  })
}

it('has each file where it stands by now, once the message is a draft again', async () => {
  stubStore()
  const found = async () =>
    (await heldFiles('c')).map(({ id, offset }) => [id, offset])
  returnMessage('c', { text, attachments: [file('a', 8), file('b', 13)] })
  await vi.waitFor(async () =>
    expect(await found()).toEqual([
      ['a', 8],
      ['b', 13],
    ]),
  )
  // Words typed ahead of them, as the draft says it: the files stay as stored.
  const places = new Map([
    ['a', 12],
    ['b', 17],
  ])
  keepReturned('c', { text: `Now ${text}`, places })
  expect(await found()).toEqual([
    ['a', 12],
    ['b', 17],
  ])
  // The chips of the composer say nothing of a place themselves.
  keepReturned('c', { attachments: [file('a'), file('b')], places })
  await vi.waitFor(async () =>
    expect(await found()).toEqual([
      ['a', 12],
      ['b', 17],
    ]),
  )
})
