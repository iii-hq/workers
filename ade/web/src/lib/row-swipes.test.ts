// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it } from 'vitest'
import {
  changeRowSwipe,
  DEFAULT_ROW_SWIPES,
  ROW_SWIPES_KEY,
  type RowSwipes,
  rowSwipeButtons,
  useRowSwipes,
} from './row-swipes'

const chat = {
  archived: false,
  asleep: false,
  pinned: false,
  canArchive: true,
  canSnooze: true,
  canWake: true,
  canPin: true,
}

describe('the buttons of a row', () => {
  it('archives all the way and snoozes by the second', () => {
    expect(rowSwipeButtons(DEFAULT_ROW_SWIPES, chat)).toEqual({
      full: 'archive',
      second: 'snooze',
    })
  })

  it('leaves out what the chat can not do now', () => {
    expect(
      rowSwipeButtons(DEFAULT_ROW_SWIPES, { ...chat, canArchive: false }),
    ).toEqual({ full: null, second: 'snooze' })
    expect(
      rowSwipeButtons(DEFAULT_ROW_SWIPES, { ...chat, canSnooze: false }),
    ).toEqual({ full: 'archive', second: null })
  })

  it('has only the way back for a chat that was put away', () => {
    const swipes: RowSwipes = { full: 'pin', second: 'snooze' }
    expect(rowSwipeButtons(swipes, { ...chat, archived: true })).toEqual({
      full: 'unarchive',
      second: null,
    })
    expect(rowSwipeButtons(swipes, { ...chat, asleep: true })).toEqual({
      full: 'wake',
      second: null,
    })
    expect(
      rowSwipeButtons(swipes, { ...chat, asleep: true, canWake: false }),
    ).toEqual({ full: null, second: null })
  })

  it('unpins a pinned chat', () => {
    expect(
      rowSwipeButtons(
        { full: 'pin', second: 'archive' },
        { ...chat, pinned: true },
      ).full,
    ).toBe('unpin')
  })
})

describe('the choice', () => {
  let swipes: RowSwipes
  function Reader() {
    swipes = useRowSwipes()
    return null
  }
  const read = (stored?: string) => {
    if (stored !== undefined) localStorage.setItem(ROW_SWIPES_KEY, stored)
    const root = createRoot(document.createElement('div'))
    act(() => root.render(createElement(Reader)))
    return () => act(() => root.unmount())
  }
  beforeEach(() => localStorage.clear())

  it('is kept, and the two stay different', () => {
    const done = read()
    expect(swipes).toEqual(DEFAULT_ROW_SWIPES)
    act(() => changeRowSwipe('full', 'pin'))
    expect(swipes).toEqual({ full: 'pin', second: 'snooze' })
    act(() => changeRowSwipe('full', 'snooze'))
    expect(swipes).toEqual({ full: 'snooze', second: 'pin' })
    act(() => changeRowSwipe('second', 'snooze'))
    expect(swipes).toEqual({ full: 'pin', second: 'snooze' })
    done()
    const again = read()
    expect(swipes).toEqual({ full: 'pin', second: 'snooze' })
    again()
  })

  it.each([
    'null',
    '{',
    '[]',
    '{"full":"delete","second":"pin"}',
    '{"full":"pin","second":"pin"}',
  ])('takes the default over what it can not read: %s', (stored) => {
    const done = read(stored)
    expect(swipes).toEqual(DEFAULT_ROW_SWIPES)
    done()
  })
})
