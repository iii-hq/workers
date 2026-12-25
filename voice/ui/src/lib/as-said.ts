/**
 * "As I said it": after a dictation the clean-up changed, the two texts of
 * it stay one click apart for as long as the text stands where it was typed.
 * Edited, sent or followed by another dictation, the offer is over, and the
 * words before the clean-up are forgotten with it.
 */

import { useSyncExternalStore } from 'react'
import { hasEditContext } from './focus-target'
import type { PlacedWords } from './held-place'

export interface Said {
  /** What the clean-up made of it. */
  text: string
  /** What was heard. */
  raw: string
}

export interface Offer extends Said {
  /** The one that stands there now. */
  shown: 'text' | 'raw'
  /** Where it was typed; null where text cannot be found again (a code editor, a terminal). */
  element: HTMLElement | null
  composer: boolean
  /** The words in the chat's box, where the console follows them. */
  words?: PlacedWords
}

const LOOK_AGAIN_MS = 400
/** The console commits an insert a moment after it was handed over. */
const FIRST_LOOKS = 5
/** An offer with no field to watch cannot know when it is over. */
const UNWATCHED_MS = 15_000

/** That `text` in what `root` shows, as a range. */
function rangeOf(root: HTMLElement, text: string): Range | null {
  const nodes: Text[] = []
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  while (walker.nextNode()) nodes.push(walker.currentNode as Text)
  const from = nodes.map((node) => node.data).join('').lastIndexOf(text)
  if (!text || from < 0) return null
  const to = from + text.length
  const range = document.createRange()
  let before = 0
  for (const node of nodes) {
    const after = before + node.length
    if (from >= before && from < after) range.setStart(node, from - before)
    if (to > before && to <= after) range.setEnd(node, to - before)
    before = after
  }
  return range
}

const isField = (element: HTMLElement): element is HTMLTextAreaElement | HTMLInputElement =>
  element instanceof HTMLTextAreaElement || element instanceof HTMLInputElement

/** Whether `text` still stands in `element`, whole. */
export function holds(element: HTMLElement, text: string): boolean {
  if (!element.isConnected) return false
  return isField(element) ? element.value.includes(text) : rangeOf(element, text) !== null
}

/** Put `next` where `text` stands, as typing over it would: undo works, frameworks hear of it. */
export function replace(element: HTMLElement, text: string, next: string): boolean {
  if (isField(element)) {
    const at = element.value.lastIndexOf(text)
    if (!text || at < 0) return false
    element.focus({ preventScroll: true })
    element.setSelectionRange(at, at + text.length)
    // biome-ignore lint/suspicious/noExplicitAny: deprecated in the types, and the one API that types like a person
    if ((document as any).execCommand?.('insertText', false, next)) return true
    element.setRangeText(next, at, at + text.length, 'end')
    element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: next }))
    return true
  }
  const range = rangeOf(element, text)
  if (!range) return false
  element.focus({ preventScroll: true })
  const selection = window.getSelection()
  selection?.removeAllRanges()
  selection?.addRange(range)
  // What a spelling correction sends: the chat's editor takes it whole, lines and all, where typing would be cut at each.
  const correction = new InputEvent('beforeinput', { bubbles: true, cancelable: true, inputType: 'insertReplacementText', data: next })
  element.dispatchEvent(correction)
  // biome-ignore lint/suspicious/noExplicitAny: as above
  return correction.defaultPrevented || Boolean((document as any).execCommand?.('insertText', false, next))
}

/** Code editors and terminals type through a proxy: what they hold is not there to be read. */
const isProxied = (element: HTMLElement) =>
  element.closest('.monaco-editor, .xterm') !== null || hasEditContext(element)

export class AsSaid {
  private offer: Offer | null = null
  private readonly listeners = new Set<() => void>()
  private timer: number | null = null

  get = (): Offer | null => this.offer

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private set(offer: Offer | null): void {
    if (offer === this.offer) return
    this.offer = offer
    for (const listener of this.listeners) listener()
  }

  end = (): void => {
    if (this.timer !== null) window.clearTimeout(this.timer)
    this.timer = null
    this.offer?.words?.release()
    this.set(null)
  }

  /** The text of `said` stands in a chat's box as `words`. */
  beginPlaced(said: Said, words: PlacedWords): void {
    this.end()
    // The clean-up may have changed only what the sentence around it does.
    if (said.text === said.raw) return words.release()
    this.set({ ...said, shown: 'text', element: words.element() as HTMLElement | null, composer: true, words })
    this.timer = window.setTimeout(this.watch, LOOK_AGAIN_MS)
  }

  /** The text of `said` was handed over: to `field`, or to the composer of a console that says no more of it. */
  begin(said: Said, where: 'field' | 'composer', field: HTMLElement | null): void {
    this.end()
    if (where === 'composer') return this.look({ ...said, shown: 'text', element: null, composer: true }, FIRST_LOOKS)
    const element = field && !isProxied(field) ? field : null
    const offer: Offer = { ...said, shown: 'text', element, composer: false }
    if (element && !holds(element, said.text)) return
    this.set(offer)
    this.timer = window.setTimeout(element ? this.watch : this.end, element ? LOOK_AGAIN_MS : UNWATCHED_MS)
  }

  /** Several chats may be open: the composer that took the text is the one that holds it. */
  private look(offer: Offer, left: number): void {
    this.timer = window.setTimeout(() => {
      const editors = [...document.querySelectorAll<HTMLElement>('[data-lexical-editor]')]
      const holding = editors.filter((editor) => holds(editor, offer.text))
      // The same words in two chats: which one got them is not known.
      if (holding.length > 1) return this.end()
      const [element] = holding
      if (!element) return left > 1 ? this.look(offer, left - 1) : this.end()
      this.set({ ...offer, element })
      this.timer = window.setTimeout(this.watch, LOOK_AGAIN_MS)
    }, LOOK_AGAIN_MS / 2)
  }

  private watch = (): void => {
    const { offer } = this
    const element = offer?.element
    if (!offer || !element) return this.end()
    if (offer.words) {
      const stands = offer.words.text()
      if (stands !== offer.text && stands !== offer.raw) return this.end()
      // An undo brings the other one back.
      const shown = stands === offer.text ? 'text' : 'raw'
      if (shown !== offer.shown) this.set({ ...offer, shown })
    } else if (!holds(element, offer[offer.shown])) {
      // An undo brings the other one back.
      const shown = offer.shown === 'text' ? 'raw' : 'text'
      if (!holds(element, offer[shown])) return this.end()
      this.set({ ...offer, shown })
    }
    this.timer = window.setTimeout(this.watch, LOOK_AGAIN_MS)
  }

  /** The other text in place of the one that stands there. */
  swap = (): void => {
    const { offer } = this
    if (!offer?.element) return
    // Undone a moment ago, it may not say so yet.
    const stands = offer.words ? (offer.words.text() === offer.raw ? 'raw' : 'text') : offer.shown
    const shown = stands === 'text' ? 'raw' : 'text'
    const swapped = offer.words
      ? offer.words.replace(offer[shown])
      : replace(offer.element, offer[stands], offer[shown])
    if (!swapped) return this.end()
    this.set({ ...offer, shown })
  }
}

export function useAsSaid(asSaid: AsSaid): Offer | null {
  return useSyncExternalStore(asSaid.subscribe, asSaid.get, () => null)
}

/** Whether `near` is drawn with the composer `offer` is for, and not with another chat's. */
export function isBeside(near: Element | null, offer: Offer): boolean {
  for (let at = near?.parentElement; at; at = at.parentElement) {
    if (at.querySelector('[data-lexical-editor]')) return at.contains(offer.element)
  }
  return false
}
