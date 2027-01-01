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
  // What was queued behind a step that failed was meant for what that step
  // would have done: a Backspace would take a letter that was there before.
  let round = 0

  function idle(sent: Promise<void>) {
    if (sent === tail && !buffer && !click) setBusy(false)
  }

  function send(action: () => Promise<void>) {
    setBusy(true)
    const mine = round
    const sent = tail.then(() => {
      if (mine !== round) return
      return runAction(() =>
        action().catch((error) => {
          round++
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

  function cancelClick() {
    if (!click) return
    click = null
    window.clearTimeout(timer)
    const sent = tail
    void sent.then(() => idle(sent))
  }

  return {
    text(text: string) {
      if (click) flush()
      setBusy(true)
      buffer += text
      window.clearTimeout(timer)
      timer = window.setTimeout(flush, TYPE_FLUSH_MS)
    },
    key(key: string) {
      flush()
      send(() => pressBrowserKey(iii, sessionId, key))
    },
    click(x: number, y: number, options?: BrowserClickOptions) {
      cancelClick()
      flush()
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
}

/** A phone may compose a whole word before committing it. Show it as it
 * grows, then replace only the ending its keyboard corrected. Backspace
 * removes one grapheme, including any combining marks. */
const letters = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

export function compose(typing: Typing, before: string, after: string, room = Number.POSITIVE_INFINITY) {
  if (before === after) return
  const had = fitting(before, room)
  const has = fitting(after, room)
  let same = 0
  while (same < had.length && had[same] === has[same]) same++
  for (let i = same; i < had.length; i++) typing.key('Backspace')
  if (same < has.length) typing.text(has.slice(same).join(''))
}

/** The letters of `text` that a field with `room` characters left has taken. */
function fitting(text: string, room: number) {
  const taken: string[] = []
  let length = 0
  for (const { segment } of letters.segment(text)) {
    length += segment.length
    if (length > room) break
    taken.push(segment)
  }
  return taken
}

/** Edits that have no keydown, including a phone's Enter and Backspace. */
export function input(typing: Typing, { inputType, data }: InputEvent) {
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

export function paste(typing: Typing, e: Pick<React.ClipboardEvent, 'clipboardData' | 'preventDefault'>) {
  const text = e.clipboardData.getData('text/plain')
  if (!text) return
  e.preventDefault()
  typing.text(text)
}
