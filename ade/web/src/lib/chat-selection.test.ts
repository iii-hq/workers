import { describe, expect, it } from 'vitest'
import {
  type ChatSelection,
  NO_SELECTION,
  selectTo,
  toggleSelected,
} from './chat-selection'

const order = ['a', 'b', 'c', 'd', 'e']
const ids = (selection: ChatSelection) => [...selection.ids].sort().join('')

describe('picking chats', () => {
  it('starts with the open chat, one by one', () => {
    const two = toggleSelected(NO_SELECTION, 'c', 'a')
    expect(ids(two)).toBe('ac')
    expect(ids(toggleSelected(two, 'a', 'a'))).toBe('c')
    expect(ids(toggleSelected(NO_SELECTION, 'a', 'a'))).toBe('a')
    expect(ids(toggleSelected(NO_SELECTION, 'b', null))).toBe('b')
  })

  it('takes a range from the open chat, and replaces it by the next one', () => {
    const down = selectTo(NO_SELECTION, 'd', order, 'b')
    expect(ids(down)).toBe('bcd')
    expect(ids(selectTo(down, 'a', order, 'b'))).toBe('ab')
  })

  it('keeps what was picked before a range', () => {
    const picked = toggleSelected(
      toggleSelected(NO_SELECTION, 'a', null),
      'c',
      null,
    )
    expect(ids(selectTo(picked, 'e', order, null))).toBe('acde')
  })

  it('picks the one alone when the start is not in the list', () => {
    expect(ids(selectTo(NO_SELECTION, 'd', order, 'gone'))).toBe('d')
    expect(ids(selectTo(NO_SELECTION, 'd', order, null))).toBe('d')
  })
})
