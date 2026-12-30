// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import {
  currentReadingPlace,
  findReadingPlace,
  readReadingPlace,
  saveReadingPlace,
} from './reading-place'
import { type FlatTimelineRow, rowIndexByEntryId } from './transcript-window'

const row = (id: string, createdAt: number): FlatTimelineRow => ({
  kind: 'message',
  key: id,
  message: { id, role: 'user', content: id, createdAt } as Message,
  staggerIndex: 0,
})
const place = (entry: string, at = 1, offset = 40) => ({ entry, at, offset })

beforeEach(() => sessionStorage.clear())

describe('the remembered place of a chat', () => {
  it('is what was saved, for each chat', () => {
    saveReadingPlace('a', place('m1', 5, 120))
    saveReadingPlace('b', place('m2'))
    expect(readReadingPlace('a')).toEqual(place('m1', 5, 120))
    expect(readReadingPlace('c')).toBeNull()
  })

  it('is gone once the chat is left at its end', () => {
    saveReadingPlace('a', place('m1'))
    saveReadingPlace('a', null)
    expect(readReadingPlace('a')).toBeNull()
  })

  it('is kept for the 100 chats left last', () => {
    for (let i = 0; i < 101; i++) saveReadingPlace(`chat-${i}`, place('m'))
    // Left again: no longer the oldest.
    saveReadingPlace('chat-1', place('m'))
    saveReadingPlace('chat-101', place('m'))
    expect(readReadingPlace('chat-0')).toBeNull()
    expect(readReadingPlace('chat-1')).not.toBeNull()
    expect(readReadingPlace('chat-2')).toBeNull()
    expect(readReadingPlace('chat-101')).not.toBeNull()
  })

  it('survives a browser that blocks storage, and rubbish in it', () => {
    sessionStorage.setItem('console:chat:reading-places', '[["a"],3,null]')
    expect(readReadingPlace('a')).toBeNull()
    sessionStorage.setItem('console:chat:reading-places', '{')
    expect(readReadingPlace('a')).toBeNull()
    const blocked = vi
      .spyOn(globalThis, 'sessionStorage', 'get')
      .mockImplementation(() => {
        throw new DOMException('blocked', 'SecurityError')
      })
    expect(readReadingPlace('a')).toBeNull()
    expect(() => saveReadingPlace('a', place('m'))).not.toThrow()
    blocked.mockRestore()
  })
})

describe('finding it again', () => {
  const rows = [row('m1', 10), row('m2', 20), row('m4', 40)]
  const find = (entry: string, at: number) =>
    findReadingPlace(place(entry, at), rows, rowIndexByEntryId(rows))

  it('is the same row and the same offset in it', () => {
    expect(find('m2', 20)).toEqual({ index: 1, offset: 40, exact: true })
  })

  it('is the next later row when that one is gone', () => {
    expect(find('m3', 30)).toEqual({
      index: 2,
      offset: 0,
      exact: false,
    })
  })

  it('is the first row there is when its page is not loaded', () => {
    expect(find('m0', 5)).toEqual({
      index: 0,
      offset: 0,
      exact: false,
    })
  })

  it('is the end when nothing later is left', () => {
    expect(find('m9', 90)).toBeNull()
  })
})

it('loses nothing of the place to rounding, however often it is left', () => {
  // A row half a pixel off, as lines of 25.5px make them.
  const rowTop = 1000.5
  let scrollTop = 1200
  const at = (top: number) => ({ top, bottom: top + 900 }) as DOMRect
  const container = document.createElement('div')
  const content = document.createElement('div')
  const node = document.createElement('div')
  node.dataset.messageRow = 'a'
  node.dataset.index = '0'
  content.append(node)
  container.getBoundingClientRect = () => at(0)
  node.getBoundingClientRect = () => at(rowTop - scrollTop)
  for (let visit = 0; visit < 5; visit++) {
    const place = currentReadingPlace(container, content, [row('a', 1)])
    // As the list lands: a whole pixel, for Safari.
    scrollTop = Math.round(rowTop + (place?.offset ?? 0))
  }
  expect(scrollTop).toBe(1200)
})
