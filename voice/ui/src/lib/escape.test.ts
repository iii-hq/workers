import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createEscape, onlyHintOpen } from './escape'

class Key extends Event {
  altKey = false; ctrlKey = false; metaKey = false; shiftKey = false; repeat = false; isComposing = false; keyCode = 27
  constructor(readonly key = 'Escape', patch: Partial<Key> = {}, readonly dialog: object | null = null, readonly terminal: object | null = null) {
    super('keydown', { cancelable: true, bubbles: true })
    Object.assign(this, patch)
    Object.defineProperty(this, 'target', { get: () => ({ closest: (what: string) => (what === '.xterm' ? this.terminal : this.dialog) }) })
  }
}

let running = true
let hint = false
let focus = 'box'
const discard = vi.fn(() => { running = false })
const own = {}
const onWindow = createEscape({ running: () => running, discard, isFor: (dialog) => dialog === own, onlyHint: () => hint, holdFocus: () => { const at = focus; return () => { focus = at } } })
/** The way of a key: down through the window, up over the document, the console's shortcuts on the window last. */
function press(key: Key): 'dictation' | 'agent' | 'other' {
  discard.mockClear()
  let went = true
  const stop = vi.spyOn(key, 'stopPropagation').mockImplementation(() => { went = false })
  onWindow(key as unknown as KeyboardEvent)
  if (went) document.dispatchEvent(key)
  stop.mockRestore()
  if (discard.mock.calls.length) return 'dictation'
  return key.defaultPrevented ? 'other' : 'agent'
}

beforeEach(() => {
  running = true
  hint = false
  focus = 'box'
  vi.stubGlobal('document', new EventTarget())
  vi.stubGlobal('window', globalThis)
})
afterEach(() => vi.unstubAllGlobals())

describe('Escape while dictating', () => {
  it('ends the recording, and the next one is the agent\'s', () => {
    const first = new Key()
    expect(press(first)).toBe('dictation')
    expect(first.defaultPrevented).toBe(true)
    expect(press(new Key())).toBe('agent')
  })
  it('leaves the key to what is open in front, also when that opened later', () => {
    const open = vi.fn((event: Event) => event.preventDefault())
    // Added while the dictation runs already: it still goes first.
    document.addEventListener('keydown', open)
    expect(press(new Key())).toBe('other')
    expect(running).toBe(true)
    document.removeEventListener('keydown', open)
    expect(press(new Key())).toBe('dictation')
  })
  it('leaves the focus where it was, though the message box lets go of it', () => {
    document.addEventListener('keydown', () => { focus = 'nowhere' })
    expect(press(new Key())).toBe('dictation')
    expect(focus).toBe('box')
    // One that is somebody else's changes nothing.
    running = true
    document.addEventListener('keydown', (event) => event.preventDefault())
    expect(press(new Key())).toBe('other')
    expect(focus).toBe('nowhere')
  })
  it('is not used up by the hint under the mouse, nor by the button that shows it', async () => {
    document.addEventListener('keydown', (event) => { event.preventDefault(); focus = 'nowhere' })
    hint = true
    expect(press(new Key())).toBe('dictation')
    await new Promise((resolve) => setTimeout(resolve, 1))
    expect(focus).toBe('box')
    // The button stops the key on its way up: it was taken on the way down.
    running = true
    discard.mockClear()
    onWindow(new Key() as unknown as KeyboardEvent)
    expect(discard).toHaveBeenCalledOnce()
  })
  it('goes before the terminal it dictates into, and leaves any other its key', () => {
    hint = true
    expect(press(new Key('Escape', {}, null, {}))).toBe('agent')
    expect(running).toBe(true)
    expect(press(new Key('Escape', {}, null, own))).toBe('dictation')
  })
  it('goes before the dialog it dictates into, and after any other', () => {
    document.addEventListener('keydown', (event) => event.preventDefault())
    expect(press(new Key('Escape', {}, {}))).toBe('other')
    expect(press(new Key('Escape', {}, own))).toBe('dictation')
  })
  it('is not for an input method, a held key, a chord or another key', () => {
    for (const key of [new Key('Escape', { isComposing: true }), new Key('Escape', { keyCode: 229 }), new Key('Escape', { repeat: true }),
      new Key('Escape', { metaKey: true }), new Key('Enter')]) expect(press(key)).toBe('agent')
    expect(running).toBe(true)
  })
  it('leaves nothing behind for a press that was stopped on its way', async () => {
    onWindow(new Key() as unknown as KeyboardEvent)
    await new Promise((resolve) => setTimeout(resolve, 1))
    document.dispatchEvent(new Key())
    expect(discard).not.toHaveBeenCalled()
  })
})

describe('Escape while a dictation is finishing', () => {
  // keys/index.tsx keeps `running` true through `stopping` (it is `!isIdle()`) but
  // lets `discard` throw away only one still recording (`isListening()`). So Escape
  // right after Finish is eaten — it never reaches the agent — yet the finishing
  // dictation keeps its words.
  it('is used up but keeps the words; only a recording one is thrown away', async () => {
    let recording = false // false = finishing (stopping), true = listening
    const thrownAway = vi.fn()
    const onEsc = createEscape({
      running: () => true,
      discard: () => { if (recording) thrownAway() },
      isFor: () => false,
      onlyHint: () => false,
      holdFocus: () => () => {},
    })
    const finishing = new Key()
    onEsc(finishing as unknown as KeyboardEvent)
    document.dispatchEvent(finishing)
    expect(finishing.defaultPrevented).toBe(true) // eaten: it never reaches the agent
    expect(thrownAway).not.toHaveBeenCalled() // the finishing dictation keeps its words
    recording = true
    const live = new Key()
    onEsc(live as unknown as KeyboardEvent)
    document.dispatchEvent(live)
    expect(thrownAway).toHaveBeenCalledOnce() // still recording: Escape throws it away
    // Let each press's one-shot document cleanup run while `document` is still stubbed.
    await new Promise((resolve) => setTimeout(resolve, 1))
  })
})

describe('what is open', () => {
  /** A page with these on it: role, whether it is a part of the page, whether it is to be seen. */
  const page = (tooltip: boolean, ...open: [role: string, inPage: boolean, seen: boolean][]) => {
    const all = open.map(([role, inPage, seen]) => ({ inPage, getAttribute: () => role, getClientRects: () => (seen ? [1] : []) }))
    vi.stubGlobal('document', {
      querySelector: () => (tooltip ? {} : null),
      querySelectorAll: () => all,
      getElementById: () => ({ contains: (one: { inPage: boolean }) => one.inPage }),
    })
    return onlyHintOpen()
  }
  it('is only a hint when nothing else hangs in front', () => {
    expect(page(false)).toBe(false)
    expect(page(true)).toBe(true)
    expect(page(true, ['menu', false, false])).toBe(true)
    expect(page(true, ['listbox', true, true])).toBe(true)
    expect(page(true, ['listbox', false, true])).toBe(false)
    expect(page(true, ['dialog', true, true])).toBe(false)
  })
})
