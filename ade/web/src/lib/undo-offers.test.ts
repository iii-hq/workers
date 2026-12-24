// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  currentUndo,
  holdUndo,
  offerUndo,
  shortcutUndo,
  UNDO_MS,
} from './undo-offers'

const offer = (kind: string, log: string[], name: string) =>
  offerUndo({
    kind,
    summary: (count) => `${count} ${kind}`,
    undo: () => log.push(`undo ${name}`),
    commit: () => log.push(`commit ${name}`),
  })

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.runAllTimers()
  vi.useRealTimers()
})

describe('undo offers', () => {
  it('takes back actions of one kind together, the newest first, once', () => {
    const log: string[] = []
    offer('drafts', log, 'a')
    offer('drafts', log, 'b')
    const notice = currentUndo()
    expect(notice?.text).toBe('2 drafts')
    notice?.undo()
    notice?.undo()
    expect(log).toEqual(['undo b', 'undo a'])
    expect(currentUndo()).toBeNull()
  })

  it('goes back to the action before once the last kind is undone', () => {
    const log: string[] = []
    offer('drafts', log, 'a')
    offer('chats', log, 'b')
    currentUndo()?.undo()
    expect(currentUndo()?.text).toBe('1 drafts')
  })

  it('stands after its time, counted from the last action', () => {
    const log: string[] = []
    offer('drafts', log, 'a')
    vi.advanceTimersByTime(UNDO_MS - 1)
    offer('drafts', log, 'b')
    vi.advanceTimersByTime(UNDO_MS - 1)
    expect(log).toEqual([])
    vi.advanceTimersByTime(1)
    expect(log).toEqual(['commit a', 'commit b'])
    expect(currentUndo()).toBeNull()
  })

  it('waits while the pointer is on it', () => {
    const log: string[] = []
    offer('drafts', log, 'a')
    holdUndo(true)
    vi.advanceTimersByTime(UNDO_MS * 3)
    expect(currentUndo()).not.toBeNull()
    holdUndo(false)
    vi.advanceTimersByTime(UNDO_MS)
    expect(log).toEqual(['commit a'])
  })

  const press = (target: Element, key = 'z', ctrlKey = true) => {
    const event = new KeyboardEvent('keydown', {
      key,
      ctrlKey,
      bubbles: true,
      cancelable: true,
    })
    target.dispatchEvent(event)
    return event
  }
  /** A field that answers the undo key itself, as the composer's editor does. */
  const editor = () => {
    const field = document.createElement('div')
    const own = vi.fn((event: Event) => event.preventDefault())
    field.addEventListener('keydown', own)
    document.body.append(field)
    return { field, own }
  }

  it('gets the shortcut before an editor that would answer it', () => {
    const log: string[] = []
    const { field, own } = editor()
    offer('drafts', log, 'a')
    press(field)
    expect(log).toEqual(['undo a'])
    expect(own).not.toHaveBeenCalled()
    // Nothing to undo any more: the key is the editor's.
    press(field)
    expect(own).toHaveBeenCalledOnce()
  })

  it('leaves the shortcut to a field the person went on typing in', () => {
    const log: string[] = []
    const { field, own } = editor()
    offer('drafts', log, 'a')
    press(field, 'x', false)
    press(field)
    expect(log).toEqual([])
    expect(own).toHaveBeenCalledTimes(2)
    expect(shortcutUndo(true)).toBeUndefined()
    shortcutUndo(false)?.()
    expect(log).toEqual(['undo a'])
  })
})
