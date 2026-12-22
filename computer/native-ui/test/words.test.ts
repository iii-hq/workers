/** What the screens say: actions in words, names, chords, and worker answers that are not what they should be. */
import { describe, expect, it } from 'vitest'
import { desktopsOf, pictureOf } from '../src/api'
import { chordKeys, chordOf, DEFAULT_KEYS } from '../src/keys'
import { doneOf, namesOf } from '../src/words'

describe('an action in words', () => {
  it.each([
    ['left click at (100, 100)', 'Clicked at the top left'],
    ['right click at (640, 400)', 'Right-clicked in the middle'],
    ['double click at (1200, 780)', 'Double-clicked at the bottom right'],
    ['type 1 chars', 'Typed 1 character'],
    ['type 24 chars', 'Typed 24 characters'],
    ['press ctrl+c', 'Pressed ctrl+c'],
    ['scroll (0, 3) at (10, 10)', 'Scrolled down'],
    ['dispatched invoke on e3 (button "Save")', 'Pressed “Save”'],
    ['something new', 'something new'],
  ])('%s', (detail, title) => {
    expect(doneOf(detail, 1280, 800).title.toLowerCase()).toBe(title.toLowerCase())
  })

  it('has no place without the size of the desktop', () => {
    expect(doneOf('left click at (100, 100)', 0, 0).title).toBe('Clicked')
  })
})

describe('what the worker answers', () => {
  it('skips a bad entry and keeps the last of a repeated id', () => {
    const list = desktopsOf([
      null,
      7,
      { endpoint: 'x' },
      { session_id: 'a', endpoint: 'one' },
      { session_id: 'a', endpoint: 'two', screen: 'big' },
    ])
    expect(list.map((d) => [d.id, d.endpoint, d.width])).toEqual([['a', 'two', 0]])
    expect(desktopsOf('nothing')).toEqual([])
  })

  it('draws only pictures', () => {
    expect(pictureOf({ frame: 'AA', mime: 'image/jpeg', frame_seq: 4 })).toEqual({
      src: 'data:image/jpeg;base64,AA',
      seq: 4,
    })
    expect(pictureOf({ frame: 'AA', mime: 'image/svg+xml', frame_seq: 4 })).toBeNull()
    expect(pictureOf({ mime: 'image/jpeg', frame_seq: 4 })).toBeNull()
  })

  it('tells two of a kind apart', () => {
    const names = namesOf(
      desktopsOf([
        { session_id: 'c1', endpoint: 'sandbox:desktop' },
        { session_id: 'c2', endpoint: 'sandbox:desktop' },
        { session_id: 'c3', endpoint: 'ws://office-pc:8000/ws' },
      ]),
    )
    expect([...names.values()]).toEqual(['Sandbox c1', 'Sandbox c2', 'office-pc'])
  })
})

describe('chords', () => {
  it('reads what a person types', () => {
    expect(chordOf('Ctrl + Shift + T')).toBe('ctrl+shift+t')
    expect(chordOf('f5')).toBe('f5')
    for (const bad of ['', '+', 'ctrl+', 'a b', 'ctrl+alt+shift+super+x']) expect(chordOf(bad)).toBeNull()
  })

  it('presses the Mac shortcut on a Mac', () => {
    expect(chordKeys('ctrl+c', 'linux')).toEqual(['ctrl', 'c'])
    expect(chordKeys('ctrl+c', 'macos')).toEqual(['cmd', 'c'])
    expect(chordKeys('alt+tab', 'macos')).toEqual(['cmd', 'tab'])
    expect(chordKeys('escape', 'macos')).toEqual(['escape'])
    // One the person made is sent as they wrote it.
    expect(chordKeys('ctrl+shift+t', 'macos')).toEqual(['ctrl', 'shift', 't'])
    expect(DEFAULT_KEYS.every((k) => chordOf(k) === k)).toBe(true)
  })
})
