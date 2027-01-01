import { describe, expect, it } from 'vitest'
import {
  bindingMatchesEvent,
  conflictIdentity,
  digitFromEvent,
  formatBinding,
  isBareKey,
  isBrowserReserved,
  isSequence,
  type KeyEventLike,
  parseBinding,
  parseSequence,
} from './bindings'

function press(
  key: string,
  modifiers: Partial<KeyEventLike> = {},
): KeyEventLike {
  return {
    key,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...modifiers,
  }
}

describe('parseBinding', () => {
  it('reads modifiers and normalizes the key', () => {
    expect(parseBinding('Mod+Shift+k')).toMatchObject({
      mod: true,
      shift: true,
      key: 'K',
    })
  })

  it('keeps a named key as written', () => {
    expect(parseBinding('ArrowDown')?.key).toBe('ArrowDown')
  })

  it.each([
    ['Mod+Up', 'ArrowUp', '↑'],
    ['Mod+down', 'ArrowDown', '↓'],
    ['Mod+Left', 'ArrowLeft', '←'],
    ['Mod+Right', 'ArrowRight', '→'],
    ['Mod+Return', 'Enter', '↵'],
    ['Mod+Del', 'Delete', 'del'],
    ['Mod+Esc', 'Escape', 'esc'],
    ['Mod+pagedown', 'PageDown', 'PageDown'],
    ['Mod+home', 'Home', 'Home'],
    ['Mod+f5', 'F5', 'F5'],
  ])('%s, as people write it, is the key %s', (written, key, printed) => {
    const event = press(key, { ctrlKey: true })
    expect(bindingMatchesEvent(written, event, 'other')).toBe(true)
    expect(formatBinding(written, 'other')).toEqual(['ctrl', printed])
    expect(conflictIdentity(written, 'other')).toBe(
      conflictIdentity(`Ctrl+${key}`, 'other'),
    )
  })

  it('matches the space bar in lower case too', () => {
    const event = press(' ', { ctrlKey: true })
    expect(bindingMatchesEvent('Mod+space', event, 'other')).toBe(true)
  })

  it('keeps the extra keys some keyboards have', () => {
    const event = press('MediaPlayPause', { ctrlKey: true })
    expect(bindingMatchesEvent('Mod+MediaPlayPause', event, 'other')).toBe(true)
  })

  it('refuses a word that is no key, which no press would ever match', () => {
    for (const binding of ['Mod+Upp', 'Mod+F25', 'Mod+Plus', 'constructor'])
      expect([binding, parseBinding(binding)]).toEqual([binding, null])
  })

  it('tells an F key with Shift from the same one without', () => {
    const shifted = press('F2', { shiftKey: true })
    expect(bindingMatchesEvent('F2', shifted, 'other')).toBe(false)
    expect(bindingMatchesEvent('Shift+F2', shifted, 'other')).toBe(true)
  })

  it('refuses an unknown modifier', () => {
    expect(parseBinding('Hyper+K')).toBeNull()
  })

  it('refuses a binding with no key of its own', () => {
    expect(parseBinding('Mod+Shift')).toBeNull()
    expect(parseBinding('')).toBeNull()
  })
})

describe('bindingMatchesEvent', () => {
  it('resolves Mod per platform', () => {
    expect(
      bindingMatchesEvent('Mod+K', press('k', { metaKey: true }), 'mac'),
    ).toBe(true)
    expect(
      bindingMatchesEvent('Mod+K', press('k', { ctrlKey: true }), 'mac'),
    ).toBe(false)
    expect(
      bindingMatchesEvent('Mod+K', press('k', { ctrlKey: true }), 'other'),
    ).toBe(true)
    expect(
      bindingMatchesEvent('Mod+K', press('k', { metaKey: true }), 'other'),
    ).toBe(false)
  })

  it('ignores the case of a letter', () => {
    expect(
      bindingMatchesEvent('Mod+K', press('K', { metaKey: true }), 'mac'),
    ).toBe(true)
  })

  it('requires every modifier to match exactly', () => {
    expect(
      bindingMatchesEvent(
        'Mod+K',
        press('k', { metaKey: true, shiftKey: true }),
        'mac',
      ),
    ).toBe(false)
    expect(
      bindingMatchesEvent(
        'Mod+Shift+K',
        press('k', { metaKey: true, shiftKey: true }),
        'mac',
      ),
    ).toBe(true)
  })

  it('matches a bare key with no modifiers held', () => {
    expect(bindingMatchesEvent('Escape', press('Escape'), 'mac')).toBe(true)
    expect(
      bindingMatchesEvent('Escape', press('Escape', { metaKey: true }), 'mac'),
    ).toBe(false)
  })

  it('maps Space to the space key value', () => {
    expect(bindingMatchesEvent('Space', press(' '), 'mac')).toBe(true)
  })

  it('lets punctuation carry its own shift', () => {
    // `?` is shift and slash on a US layout and unshifted on others; both are
    // the same shortcut to the person pressing it.
    expect(
      bindingMatchesEvent('?', press('?', { shiftKey: true }), 'mac'),
    ).toBe(true)
    expect(bindingMatchesEvent('?', press('?'), 'mac')).toBe(true)
    // Other modifiers still have to be absent.
    expect(bindingMatchesEvent('?', press('?', { metaKey: true }), 'mac')).toBe(
      false,
    )
  })

  it('honours Shift when the binding names it', () => {
    // `?` is layout-independent; `Shift+/` is a physical chord and means it.
    expect(
      bindingMatchesEvent('Shift+/', press('/', { shiftKey: true }), 'mac'),
    ).toBe(true)
    expect(bindingMatchesEvent('Shift+/', press('/'), 'mac')).toBe(false)
  })

  it('does not match a different key', () => {
    expect(
      bindingMatchesEvent('Mod+K', press('j', { metaKey: true }), 'mac'),
    ).toBe(false)
  })

  it('reads the physical key when ⌥ turns a letter into another character', () => {
    const optionC = press('ç', { altKey: true, code: 'KeyC' })
    expect(bindingMatchesEvent('Alt+C', optionC, 'mac')).toBe(true)
    // ⌥N is a dead key on a US Mac layout.
    const optionN = press('Dead', { altKey: true, code: 'KeyN' })
    expect(bindingMatchesEvent('Alt+N', optionN, 'mac')).toBe(true)
    expect(bindingMatchesEvent('Alt+W', optionC, 'mac')).toBe(false)
    // Without Alt in the binding the fallback never applies.
    expect(bindingMatchesEvent('C', press('ç', { code: 'KeyC' }), 'mac')).toBe(
      false,
    )
  })

  it('keeps the typed letter over the position when the layout gives one', () => {
    // AZERTY: the key in QWERTY's Q slot types `a`.
    const azertyA = press('a', { altKey: true, code: 'KeyQ' })
    expect(bindingMatchesEvent('Alt+A', azertyA, 'mac')).toBe(true)
    expect(bindingMatchesEvent('Alt+Q', azertyA, 'mac')).toBe(false)
  })

  it('reaches punctuation through its physical key when the layout moved it', () => {
    // Brazilian-Pro reports the backquote key as Dead; ABNT2 puts `'` there.
    expect(
      bindingMatchesEvent(
        'Ctrl+`',
        press('Dead', { ctrlKey: true, code: 'Backquote' }),
        'mac',
      ),
    ).toBe(true)
    expect(
      bindingMatchesEvent(
        'Ctrl+`',
        press("'", { ctrlKey: true, code: 'Backquote' }),
        'other',
      ),
    ).toBe(true)
    // The physical key carries no shift state, so Shift has to agree.
    expect(
      bindingMatchesEvent(
        'Ctrl+`',
        press('~', { ctrlKey: true, shiftKey: true, code: 'Backquote' }),
        'mac',
      ),
    ).toBe(false)
    // No `code` (a synthetic event) keeps the plain key comparison.
    expect(
      bindingMatchesEvent('Ctrl+`', press('Dead', { ctrlKey: true }), 'mac'),
    ).toBe(false)
  })

  it.each([
    ['[', '{', 'BracketLeft'],
    [']', '}', 'BracketRight'],
  ])(
    'keeps Alt+%s separate from Alt+%s on the same physical key',
    (key, shifted, code) => {
      // Layouts and synthetic browser events can produce braces without Shift.
      for (const shiftKey of [false, true]) {
        const event = press(shifted, { altKey: true, shiftKey, code })
        expect(bindingMatchesEvent(`Alt+${key}`, event, 'other')).toBe(false)
        expect(bindingMatchesEvent(`Alt+${shifted}`, event, 'other')).toBe(true)
      }
    },
  )
})

describe('formatBinding', () => {
  it('spells the chord for the platform', () => {
    expect(formatBinding('Mod+K', 'mac')).toEqual(['⌘', 'K'])
    expect(formatBinding('Mod+K', 'other')).toEqual(['ctrl', 'K'])
    expect(formatBinding('Mod+Shift+P', 'mac')).toEqual(['⌘', '⇧', 'P'])
  })

  it('prints a sequence chord by chord with "then" between', () => {
    expect(formatBinding('G C', 'mac')).toEqual(['G', 'then', 'C'])
    expect(formatBinding('G Shift+C', 'other')).toEqual([
      'G',
      'then',
      'shift',
      'C',
    ])
  })

  it('labels named keys', () => {
    expect(formatBinding('Escape', 'mac')).toEqual(['esc'])
    expect(formatBinding('ArrowUp', 'mac')).toEqual(['↑'])
  })

  it('returns the input when it cannot parse it', () => {
    expect(formatBinding('Hyper+K', 'mac')).toEqual(['Hyper+K'])
  })
})

describe('conflictIdentity', () => {
  it('collapses Mod and Cmd on a Mac, not elsewhere', () => {
    expect(conflictIdentity('Mod+K', 'mac')).toBe(
      conflictIdentity('Cmd+K', 'mac'),
    )
    expect(conflictIdentity('Mod+K', 'other')).not.toBe(
      conflictIdentity('Cmd+K', 'other'),
    )
  })

  it('treats punctuation as one chord however it is shifted', () => {
    // Not the matching rule, on purpose: `?` matches shifted or not, so it
    // overlaps `Shift+?`. Registering both would fire both on one keystroke,
    // which is exactly what the conflict check exists to refuse.
    expect(conflictIdentity('?', 'mac')).toBe(
      conflictIdentity('Shift+?', 'mac'),
    )
  })

  it('keeps distinct chords distinct', () => {
    expect(conflictIdentity('Mod+K', 'mac')).not.toBe(
      conflictIdentity('Mod+Shift+K', 'mac'),
    )
  })
})

describe('isBrowserReserved', () => {
  it('flags the chords a page cannot count on receiving', () => {
    expect(isBrowserReserved('Mod+W', 'mac')).toBe(true)
    expect(isBrowserReserved('Mod+T', 'other')).toBe(true)
    expect(isBrowserReserved('Mod+1', 'mac')).toBe(true)
    // Print: delivered to the page, but not ours to take.
    expect(isBrowserReserved('Mod+P', 'mac')).toBe(true)
    expect(isBrowserReserved('Mod+P', 'other')).toBe(true)
    // Same chord written the platform-specific way.
    expect(isBrowserReserved('Cmd+W', 'mac')).toBe(true)
    expect(isBrowserReserved('Ctrl+W', 'other')).toBe(true)
  })

  it('reserves per platform, because the chord is per platform', () => {
    // ctrl+N opens a window on Windows and Linux; on a Mac that menu item is
    // ⌘N and ctrl+N is free for an app to take.
    expect(isBrowserReserved('Ctrl+N', 'other')).toBe(true)
    expect(isBrowserReserved('Ctrl+N', 'mac')).toBe(false)
  })

  it('reserves the Mac-only menu chords', () => {
    // The obvious chord for a settings screen opens Chrome's preferences.
    expect(isBrowserReserved('Mod+,', 'mac')).toBe(true)
    expect(isBrowserReserved('Mod+,', 'other')).toBe(false)
  })

  it('leaves bare keys alone', () => {
    for (const binding of ['1', 't', ',', '\\', '?']) {
      expect({ binding, mac: isBrowserReserved(binding, 'mac') }).toEqual({
        binding,
        mac: false,
      })
      expect({ binding, other: isBrowserReserved(binding, 'other') }).toEqual({
        binding,
        other: false,
      })
    }
  })

  it('leaves ordinary chords alone', () => {
    expect(isBrowserReserved('Mod+K', 'mac')).toBe(false)
    expect(isBrowserReserved('?', 'mac')).toBe(false)
    expect(isBrowserReserved('Mod+Shift+K', 'other')).toBe(false)
  })
})

describe('sequences', () => {
  it('splits and parses every chord', () => {
    expect(isSequence('G C')).toBe(true)
    expect(isSequence('Mod+K')).toBe(false)
    expect(parseSequence('G C')?.map((chord) => chord.key)).toEqual(['G', 'C'])
    expect(parseSequence('G Hyper+C')).toBeNull()
    expect(parseBinding('G C')).toBeNull()
  })

  it('never matches a whole sequence against one keystroke', () => {
    expect(bindingMatchesEvent('G C', press('c'), 'mac')).toBe(false)
  })

  it('is reserved when any chord of it is', () => {
    expect(isBrowserReserved('G Mod+W', 'mac')).toBe(true)
    expect(isBrowserReserved('G C', 'mac')).toBe(false)
  })

  it('has an identity per chord', () => {
    expect(conflictIdentity('G C', 'mac')).toBe('++++G ++++C')
  })
})

describe('isBareKey', () => {
  it('flags a key that would type a character', () => {
    for (const binding of [
      't',
      'T',
      '7',
      '/',
      '`',
      '?',
      'Shift+W',
      'Shift+/',
    ]) {
      expect([binding, isBareKey(binding)]).toEqual([binding, true])
    }
  })

  it('lets a named key stay bare', () => {
    for (const binding of [
      'Escape',
      'Enter',
      'End',
      'F2',
      'ArrowDown',
      'Shift+Tab',
    ]) {
      expect([binding, isBareKey(binding)]).toEqual([binding, false])
    }
  })

  it('accepts any real modifier', () => {
    for (const binding of [
      'Mod+K',
      'Cmd+P',
      'Ctrl+J',
      'Alt+Z',
      'Ctrl+Shift+ArrowRight',
    ]) {
      expect([binding, isBareKey(binding)]).toEqual([binding, false])
    }
  })

  it('judges a sequence by its first chord', () => {
    expect(isBareKey('Q L')).toBe(true)
    expect(isBareKey('Ctrl+G C')).toBe(false)
    expect(isBareKey('Hyper+Q')).toBe(false)
  })
})

describe('keyboards that put the characters elsewhere', () => {
  const press = (key: string, code: string, extra = {}) => ({
    key,
    code,
    metaKey: false,
    ctrlKey: true,
    altKey: false,
    shiftKey: false,
    ...extra,
  })

  it('takes a digit from its key, whatever AZERTY or Shift types there', () => {
    const one = press('&', 'Digit1')
    expect(bindingMatchesEvent('Ctrl+1', one, 'mac')).toBe(true)
    expect(digitFromEvent(one)).toBe('1')
    const shifted = press('!', 'Digit1', { shiftKey: true })
    expect(bindingMatchesEvent('Ctrl+Shift+1', shifted, 'mac')).toBe(true)
    expect(bindingMatchesEvent('Ctrl+1', shifted, 'mac')).toBe(false)
    expect(digitFromEvent({ ...one, ctrlKey: false })).toBeNull()
  })

  it('takes a bracket by its character before its position (JIS)', () => {
    const left = press('[', 'BracketRight', { metaKey: true })
    expect(bindingMatchesEvent('Ctrl+Cmd+]', left, 'mac')).toBe(false)
    expect(bindingMatchesEvent('Ctrl+Cmd+[', left, 'mac')).toBe(true)
    const right = press('}', 'Backslash', { shiftKey: true })
    expect(bindingMatchesEvent('Ctrl+Shift+]', right, 'other')).toBe(true)
    expect(bindingMatchesEvent('Ctrl+Shift+[', right, 'other')).toBe(false)
    // Where neither is typed, the position still counts (German).
    const german = press('Ü', 'BracketLeft', { shiftKey: true })
    expect(bindingMatchesEvent('Ctrl+Shift+[', german, 'other')).toBe(true)
  })

  it('leaves a page the bracket without Shift', () => {
    expect(conflictIdentity('Ctrl+Shift+]', 'other')).not.toBe(
      conflictIdentity('Ctrl+]', 'other'),
    )
    expect(conflictIdentity('Shift+?', 'other')).toBe(
      conflictIdentity('?', 'other'),
    )
  })
})
