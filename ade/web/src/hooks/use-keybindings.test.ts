import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  allowsWhileTyping,
  CHORD_TIMEOUT_MS,
  createKeyDispatcher,
  type DispatchEvent,
} from './use-keybindings'

function key(
  k: string,
  extra: Partial<DispatchEvent> = {},
): DispatchEvent & { defaultPrevented: boolean } {
  const event = {
    key: k,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    isComposing: false,
    repeat: false,
    target: null,
    defaultPrevented: false,
    preventDefault() {
      event.defaultPrevented = true
    },
    ...extra,
  }
  return event
}

/** The guard reads one dataset entry, so a field stands in for the element. */
function field(allow?: string): EventTarget {
  return {
    dataset: allow === undefined ? {} : { keybindingsAllow: allow },
  } as unknown as EventTarget
}

describe('allowsWhileTyping', () => {
  it('hands back only the actions the field names', () => {
    const input = field('workspace.selectByIndex panel.split')

    expect(allowsWhileTyping(input, 'workspace.selectByIndex')).toBe(true)
    expect(allowsWhileTyping(input, 'panel.split')).toBe(true)
    // The workspace key is a letter, so this box still spells its own query.
    expect(allowsWhileTyping(input, 'workspace.create')).toBe(false)
  })

  it('accepts a comma-separated list as readily as a spaced one', () => {
    expect(
      allowsWhileTyping(field('panel.split,app.settings'), 'app.settings'),
    ).toBe(true)
  })

  it('keeps every key for a field that opts into nothing', () => {
    expect(allowsWhileTyping(field(), 'panel.split')).toBe(false)
    expect(allowsWhileTyping(field(''), 'panel.split')).toBe(false)
    expect(allowsWhileTyping(null, 'panel.split')).toBe(false)
  })

  it('does not match an action whose id merely starts the same way', () => {
    expect(allowsWhileTyping(field('panel.splitter'), 'panel.split')).toBe(
      false,
    )
  })
})

describe('createKeyDispatcher', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('moves between panes with braces without opening or closing a pane', () => {
    const seen: string[] = []
    const dispatcher = createKeyDispatcher(
      () => ({
        'panel.split': () => seen.push('split'),
        'panel.close': () => seen.push('close'),
        'panel.next': () => seen.push('next'),
        'panel.previous': () => seen.push('previous'),
      }),
      'other',
    )
    dispatcher.onKeyDown(key('}', { altKey: true, code: 'BracketRight' }))
    dispatcher.onKeyDown(key('{', { altKey: true, code: 'BracketLeft' }))
    expect(seen).toEqual(['next', 'previous'])
  })

  it('ignores the bare keys and fires their modifier chords', () => {
    const seen: string[] = []
    const dispatcher = createKeyDispatcher(
      () => ({
        'workspace.create': () => seen.push('create'),
        'workspace.selectByIndex': (index) => seen.push(`select ${index}`),
        'palette.toggle': () => seen.push('palette'),
      }),
      'mac',
    )
    dispatcher.onKeyDown(key('t'))
    dispatcher.onKeyDown(key('3'))
    expect(seen).toEqual([])
    dispatcher.onKeyDown(key('t', { ctrlKey: true }))
    dispatcher.onKeyDown(key('3', { ctrlKey: true }))
    dispatcher.onKeyDown(key('k', { metaKey: true }))
    expect(seen).toEqual(['create', 'select 2', 'palette'])
  })

  it('goes to another chat while typing, but not behind a dialog', () => {
    const inside = (dialog: boolean) =>
      ({
        tagName: 'TEXTAREA',
        dataset: {},
        closest: (selector: string) =>
          dialog && selector.includes('dialog') ? {} : null,
      }) as unknown as EventTarget
    const press = (platform: 'mac' | 'other', dialog = false) => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({
          'chat.next': () => seen.push('next'),
          'chat.previous': () => seen.push('previous'),
          'chat.selectByIndex': (index) => seen.push(`chat ${index}`),
          'workspace.selectByIndex': (index) => seen.push(`tab ${index}`),
          'panel.split': () => seen.push('split'),
          'panel.next': () => seen.push('panel'),
        }),
        platform,
      )
      const target = inside(dialog)
      const mac = platform === 'mac'
      const step = mac
        ? { ctrlKey: true, metaKey: true, target }
        : { ctrlKey: true, shiftKey: true, target }
      dispatcher.onKeyDown(
        key(mac ? ']' : '}', { ...step, code: 'BracketRight' }),
      )
      dispatcher.onKeyDown(
        key(mac ? '[' : '{', { ...step, code: 'BracketLeft' }),
      )
      dispatcher.onKeyDown(
        mac
          ? key('#', { ctrlKey: true, shiftKey: true, target, code: 'Digit3' })
          : key('#', { altKey: true, shiftKey: true, target, code: 'Digit3' }),
      )
      return seen
    }
    for (const platform of ['mac', 'other'] as const) {
      expect(press(platform)).toEqual(['next', 'previous', 'chat 2'])
      expect(press(platform, true)).toEqual([])
    }
  })

  it('goes to a page on one ⌃⌘ chord', () => {
    const seen: string[] = []
    const dispatcher = createKeyDispatcher(
      () => ({ 'page.chat': () => seen.push('chat') }),
      'mac',
    )
    dispatcher.onKeyDown(key('c'))
    dispatcher.onKeyDown(key('c', { metaKey: true }))
    expect(seen).toEqual([])
    const chord = key('c', { ctrlKey: true, metaKey: true, code: 'KeyC' })
    dispatcher.onKeyDown(chord)
    expect(chord.defaultPrevented).toBe(true)
    expect(seen).toEqual(['chat'])
  })

  it('stands down inside a declared standdown surface', () => {
    const seen: string[] = []
    const dispatcher = createKeyDispatcher(
      () => ({ 'workspace.create': () => seen.push('create') }),
      'mac',
    )
    const editorChild = {
      tagName: 'DIV',
      dataset: {},
      closest: (selector: string) =>
        selector.includes('data-keybindings-standdown') ? {} : null,
    } as unknown as EventTarget
    dispatcher.onKeyDown(key('t', { target: editorChild }))
    expect(seen).toEqual([])
  })

  it('leaves ⌃⌘C alone in a field instead of going to chat', () => {
    const seen: string[] = []
    const dispatcher = createKeyDispatcher(
      () => ({ 'page.chat': () => seen.push('chat') }),
      'mac',
    )
    const input = { tagName: 'INPUT', dataset: {} } as unknown as EventTarget
    const chord = key('c', {
      ctrlKey: true,
      metaKey: true,
      code: 'KeyC',
      target: input,
    })
    dispatcher.onKeyDown(chord)
    expect(chord.defaultPrevented).toBe(false)
    expect(seen).toEqual([])
  })

  describe('pane-scoped page commands', () => {
    const pane = (id: string) => {
      const root = { dataset: { workspacePaneId: id } }
      return {
        tagName: 'DIV',
        dataset: {},
        closest: (selector: string) =>
          selector.includes('workspace-pane-id') ? root : null,
      } as unknown as EventTarget
    }
    const entry = (
      paneId: string,
      binding: string,
      run: () => void,
      extra: Partial<{
        enabled: () => boolean
        firesWhileTyping: boolean
      }> = {},
    ) => ({
      key: `page.${binding}`,
      pageId: 'page',
      source: 'page' as const,
      paneId,
      bindings: [binding],
      command: { id: binding, title: binding, run, ...extra },
    })

    it('fires only while focus is inside the pane that registered it', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({}),
        'mac',
        (paneId) =>
          paneId === 'pane-1'
            ? [entry('pane-1', 'P', () => seen.push('open'))]
            : [],
      )
      dispatcher.onKeyDown(key('p', { target: pane('pane-2') }))
      dispatcher.onKeyDown(key('p'))
      expect(seen).toEqual([])
      const inside = key('p', { target: pane('pane-1') })
      dispatcher.onKeyDown(inside)
      expect(seen).toEqual(['open'])
      expect(inside.defaultPrevented).toBe(true)
    })

    it('never shadows the palette chord and skips a disabled command', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({ 'palette.toggle': () => seen.push('palette') }),
        'mac',
        () => [
          entry('pane-1', 'Mod+K', () => seen.push('page-k')),
          entry('pane-1', 'X', () => seen.push('page-x'), {
            enabled: () => false,
          }),
        ],
      )
      dispatcher.onKeyDown(key('k', { metaKey: true, target: pane('pane-1') }))
      dispatcher.onKeyDown(key('x', { target: pane('pane-1') }))
      expect(seen).toEqual(['palette'])
    })

    it('still answers for the pane focus was last in once focus fell to the body', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({}),
        'mac',
        (paneId) =>
          paneId === 'pane-1'
            ? [entry('pane-1', 'Ctrl+`', () => seen.push('toggle'))]
            : [],
      )
      // Nothing was ever focused: no pane to fall back to.
      dispatcher.onKeyDown(key('`', { ctrlKey: true }))
      expect(seen).toEqual([])
      // The terminal the chord closed took the focus with it; the next
      // keystroke arrives from the body and still reaches the pane.
      dispatcher.onFocusIn(pane('pane-1'))
      dispatcher.onKeyDown(key('`', { ctrlKey: true }))
      expect(seen).toEqual(['toggle'])
      // Focus moving into another pane retargets the fallback.
      dispatcher.onFocusIn(pane('pane-2'))
      dispatcher.onKeyDown(key('`', { ctrlKey: true }))
      expect(seen).toEqual(['toggle'])
    })

    it('lets a pending page prefix take a letter that is also a single key', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({}),
        'mac',
        () => [
          entry('pane-1', 'Q T', () => seen.push('chord')),
          entry('pane-1', 'T', () => seen.push('single')),
        ],
      )
      dispatcher.onKeyDown(key('q', { target: pane('pane-1') }))
      dispatcher.onKeyDown(key('t', { target: pane('pane-1') }))
      expect(seen).toEqual(['chord'])
      dispatcher.onKeyDown(key('t', { target: pane('pane-1') }))
      expect(seen).toEqual(['chord', 'single'])
    })

    it('forgets a page prefix after the timeout', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({}),
        'mac',
        () => [entry('pane-1', 'Q C', () => seen.push('chord'))],
      )
      dispatcher.onKeyDown(key('q', { target: pane('pane-1') }))
      vi.advanceTimersByTime(CHORD_TIMEOUT_MS + 1)
      dispatcher.onKeyDown(key('c', { target: pane('pane-1') }))
      expect(seen).toEqual([])
    })

    it('completes a page chord and stands down in a field unless asked', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({}),
        'mac',
        () => [
          entry('pane-1', 'Q L', () => seen.push('line')),
          entry('pane-1', 'Escape', () => seen.push('stop'), {
            firesWhileTyping: true,
          }),
        ],
      )
      dispatcher.onKeyDown(key('q', { target: pane('pane-1') }))
      dispatcher.onKeyDown(key('l', { target: pane('pane-1') }))
      expect(seen).toEqual(['line'])

      const field = {
        tagName: 'TEXTAREA',
        dataset: {},
        closest: (selector: string) =>
          selector.includes('workspace-pane-id')
            ? { dataset: { workspacePaneId: 'pane-1' } }
            : null,
      } as unknown as EventTarget
      dispatcher.onKeyDown(key('q', { target: field }))
      dispatcher.onKeyDown(key('l', { target: field }))
      dispatcher.onKeyDown(key('Escape', { target: field }))
      expect(seen).toEqual(['line', 'stop'])
    })

    it('leaves a key a component already answered alone', () => {
      const seen: string[] = []
      const dispatcher = createKeyDispatcher(
        () => ({ 'workspace.create': () => seen.push('create') }),
        'mac',
      )
      dispatcher.onKeyDown(key('t', { defaultPrevented: true }))
      expect(seen).toEqual([])
    })
  })
})
