import type { ExtensionIii } from '@iii-dev/console-ui'
import { type BrowserClickOptions, clickBrowserAt, pressBrowserKey, typeBrowserText } from '../lib/browser'

const TYPE_FLUSH_MS = 200
const DOUBLE_CLICK_WINDOW_MS = 220

/** A click changes where the next letter goes. Queue clicks, text batches and
 * individual keys together, even across a slow round trip. */
export function pictureInput(
  iii: ExtensionIii,
  sessionId: string,
  runAction: (action: () => Promise<void>) => Promise<void>,
  setBusy: (busy: boolean) => void,
) {
  let tail = Promise.resolve()
  let buffer = ''
  let click: (() => Promise<void>) | null = null
  let timer: number | undefined
  // A click and what is typed after it belong together. What stands behind a
  // step that failed was meant for what that step would have done: a Backspace
  // would take a letter that was there before. The next click starts anew.
  let place = { failed: false }

  function idle(sent: Promise<void>) {
    if (sent === tail && !buffer && !click) setBusy(false)
  }

  function send(action: () => Promise<void>) {
    setBusy(true)
    const mine = place
    const sent = tail.then(() => {
      if (mine.failed) return
      return runAction(() =>
        action().catch((error) => {
          mine.failed = true
          throw error
        }),
      )
    })
    tail = sent
    void sent.then(() => idle(sent))
  }

  function flush() {
    window.clearTimeout(timer)
    if (click) send(click)
    click = null
    const text = buffer
    buffer = ''
    if (text) send(() => typeBrowserText(iii, sessionId, text))
    return tail
  }

  /** Where the next letter goes. After a failure that is a new place, and what
   * was written before it goes with the old one. */
  function here() {
    if (place.failed) {
      flush()
      place = { failed: false }
    }
    return place
  }

  function cancelClick() {
    if (!click) return
    click = null
    window.clearTimeout(timer)
    const sent = tail
    void sent.then(() => idle(sent))
  }

  return {
    place: here,
    text(text: string) {
      here()
      if (click) flush()
      setBusy(true)
      buffer += text
      window.clearTimeout(timer)
      timer = window.setTimeout(flush, TYPE_FLUSH_MS)
    },
    key(key: string) {
      here()
      flush()
      send(() => pressBrowserKey(iii, sessionId, key))
    },
    click(x: number, y: number, options?: BrowserClickOptions) {
      cancelClick()
      flush()
      place = { failed: false }
      const act = () => clickBrowserAt(iii, sessionId, x, y, options)
      if (options) send(act)
      else {
        // A double click replaces its first click. Typing settles it sooner.
        setBusy(true)
        click = act
        timer = window.setTimeout(flush, DOUBLE_CLICK_WINDOW_MS)
      }
    },
    cancelClick,
    flush,
  }
}

export interface Typing {
  text: (text: string) => void
  key: (key: 'Enter' | 'Backspace') => void
  /** What the next letter belongs to: another value after a click or a failure. */
  place: () => unknown
}

/** A phone may compose a whole word before committing it. Show it as it
 * grows, then replace only the ending its keyboard corrected. Once something
 * failed, the click before it or a part of the word, the rest is left out: it
 * would land, or take letters back, where the person didn't write. It may go on
 * over another connection. */
export function composition(began: Typing) {
  let shown = ''
  let last = began
  let place = began.place()
  return (typing: Typing, text: string) => {
    if (last.place() !== place) return
    last = typing
    place = typing.place()
    compose(typing, shown, text)
    shown = text
  }
}

const letters = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

/** Backspace removes one grapheme, including any combining marks. */
export function compose(typing: Pick<Typing, 'text' | 'key'>, before: string, after: string) {
  if (before === after) return
  const had = Array.from(letters.segment(before), ({ segment }) => segment)
  const has = Array.from(letters.segment(after), ({ segment }) => segment)
  let same = 0
  while (same < had.length && had[same] === has[same]) same++
  for (let i = same; i < had.length; i++) typing.key('Backspace')
  if (same < has.length) typing.text(has.slice(same).join(''))
}

/** Edits that have no keydown, including a phone's Enter and Backspace. */
export function input(typing: Pick<Typing, 'text' | 'key'>, { inputType, data }: InputEvent) {
  if (inputType === 'deleteContentBackward') typing.key('Backspace')
  else if (inputType === 'insertLineBreak' || inputType === 'insertParagraph' || data === '\n') typing.key('Enter')
  else if (inputType.startsWith('insert') && inputType !== 'insertCompositionText' && data) typing.text(data)
}

/** Keys forwarded as `browser::act {action:'press'}` (worker key_spec set). */
const PRESS_KEYS: ReadonlySet<string> = new Set([
  'Enter',
  'Tab',
  'Escape',
  'Backspace',
  'Delete',
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Home',
  'End',
  'PageUp',
  'PageDown',
])

export function usesInputMethod(e: KeyboardEvent) {
  return e.isComposing || e.keyCode === 229 || e.key === 'Process' || e.key === 'Dead'
}

export function keyRoute(e: KeyboardEvent) {
  if (e.key === 'Escape' && e.shiftKey) return 'leave'
  if (usesInputMethod(e) || e.getModifierState('AltGraph')) return 'input'
  if (e.metaKey || e.ctrlKey || e.altKey) return 'shortcut'
  if (PRESS_KEYS.has(e.key)) return 'press'
  if ([...e.key].length === 1) return 'character'
}

export function paste(typing: Pick<Typing, 'text'>, e: Pick<React.ClipboardEvent, 'clipboardData' | 'preventDefault'>) {
  const text = e.clipboardData.getData('text/plain')
  if (!text) return
  e.preventDefault()
  typing.text(text)
}
