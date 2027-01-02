/**
 * Lights the word that is heard, keeps it in view, and reads on from a word
 * that is clicked. The light is the CSS Custom Highlight API, as for a side
 * chat's quotes: the messages themselves are not touched. How the page goes
 * along is T3 Code's (`apps/web/src/speech/readAloudHighlight.ts`), see
 * `THIRD_PARTY_NOTICES.md`.
 */

import { Alignment, type TextRange } from './align'
import type { Passage, Reader } from './reader'
import { blockAround, offsetAt, rangeAt, shownText, wordUnder } from './shown'

/** After somebody scrolls, the page waits this long, and for the word to be back in view. */
const PAUSE_MS = 3_000
/** A scroll of ours glides for no longer than this; one that comes later is somebody else's. */
const OWN_SCROLL_MS = 900
/** A second click within this time selects the word, and reads nothing. */
const DOUBLE_CLICK_MS = 280
/** The page holds still this long after the pointer comes to a word, so that a click hits it. */
const HOVER_HOLD_MS = 1_500
/** The word stays in the middle of the chat; where it leaves that band, it goes to 40 %. */
const BAND = { top: 0.2, bottom: 0.8, target: 0.4 }
/** A reply that is brought back takes a moment to be drawn, and the page to come to rest. */
const RETURN = { every: 100, tries: 20, settles: 500 }
const SCROLL_KEYS = new Set(['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '])

const canLight = () => typeof CSS !== 'undefined' && !!CSS.highlights && typeof Highlight !== 'undefined'

/** The light of one kind, shared by every reader of the page. */
function light(name: 'block' | 'word' | 'hover', priority: number): Highlight {
  const id = `voice-read-${name}`
  const known = CSS.highlights.get(id)
  if (known) return known
  const made = new Highlight()
  made.priority = priority
  CSS.highlights.set(id, made)
  return made
}

/**
 * A chat at its end is kept there: whatever makes it a little shorter or longer
 * pulls the page back, away from the word. Asked not to, it offers the way back.
 */
function letGoOfTheEnd(scroller: HTMLElement) {
  if (scroller.dataset.tailScroll === 'paused') return
  const isHeard = !scroller.dispatchEvent(new CustomEvent('iii:stop-following', { cancelable: true }))
  // A console from before that only knows it from a turn of the wheel.
  if (!isHeard) scroller.dispatchEvent(new WheelEvent('wheel', { deltaY: -1, bubbles: true }))
}

export class Lights {
  private lit: Array<[Highlight, Range]> = []
  private hover: Range | null = null
  private hoveredAt = Number.NEGATIVE_INFINITY
  /** When the person scrolled last; null while the page goes along. */
  private scrolledAt: number | null = null
  private ownScrollUntil = 0
  private clicked: ReturnType<typeof setTimeout> | undefined
  private returning: ReturnType<typeof setTimeout> | undefined
  private word: Range | null = null
  /** The same in what is said. */
  private said: TextRange | null = null
  private away: 'above' | 'below' | null = null
  private readonly awayListeners = new Set<() => void>()
  private passage: Passage | null = null
  private scroller: HTMLElement | null = null
  private alignment: Alignment | null = null
  private readonly off: () => void

  constructor(private readonly reader: Reader) {
    this.off = canLight() ? reader.subscribe(this.paint) : () => {}
  }

  /** Where the word that is heard is, while it is out of view and there is a way back to it. */
  getAway = (): 'above' | 'below' | null => this.away
  subscribeAway = (listener: () => void) => {
    this.awayListeners.add(listener)
    return () => { this.awayListeners.delete(listener) }
  }

  /** The word that is heard, while the page has it: of a row that left, the range falls together where the row was. */
  private get wordOnPage(): Range | null {
    return this.word?.startContainer.isConnected && !this.word.collapsed ? this.word : null
  }

  /** Back to the word, and along with it again. */
  goBack = () => {
    this.scrolledAt = null
    this.hoveredAt = Number.NEGATIVE_INFINITY
    if (this.wordOnPage) {
      this.goAlong(this.wordOnPage, true)
      return
    }
    const { passage } = this
    if (!passage?.reveal) return
    // The console brings the reply back, not the word, and its scrolling is none of the person's.
    this.ownScrollUntil = performance.now() + RETURN.every * RETURN.tries + RETURN.settles
    passage.reveal()
    this.returnTo(passage, RETURN.tries)
  }

  private returnTo(passage: Passage, tries: number) {
    clearTimeout(this.returning)
    this.returning = setTimeout(() => {
      if (this.passage !== passage || this.scrolledAt !== null) return
      // Also while it is paused, when no new word asks for it.
      this.paint()
      if (this.wordOnPage) this.returning = setTimeout(this.paint, RETURN.settles)
      else if (tries > 1) this.returnTo(passage, tries - 1)
    }, RETURN.every)
  }

  private measure() {
    let next: typeof this.away = null
    if (this.wordOnPage && this.scroller) {
      const box = this.wordOnPage.getBoundingClientRect()
      const view = this.scroller.getBoundingClientRect()
      next = box.bottom < view.top ? 'above' : box.top > view.bottom ? 'below' : null
    } else if (this.word && this.passage?.reveal) {
      // Its row left the page: it went the way it was last seen going.
      next = this.away ?? 'below'
    }
    if (next === this.away) return
    this.away = next
    for (const listener of this.awayListeners) listener()
  }

  private align(text: string, shown: string): Alignment {
    if (this.alignment?.text !== text || this.alignment.shown !== shown) this.alignment = new Alignment(text, shown)
    return this.alignment
  }

  private clear() {
    for (const [on, range] of this.lit) on.delete(range)
    this.lit = []
  }

  private add(name: 'block' | 'word', priority: number, range: Range | null) {
    if (!range) return
    const on = light(name, priority)
    on.add(range)
    this.lit.push([on, range])
  }

  private paint = () => {
    const heard = this.reader.getHeard()
    // A dash or an emoji by itself has no word on the page to find: the last one stays lit.
    const silent = heard && !/[\p{L}\p{N}]/u.test(heard.text.slice(heard.word.start, heard.word.end))
    const stays = silent && heard.passage === this.passage
    if (stays && this.lit.length && this.wordOnPage) return
    this.clear()
    if (!heard) {
      this.word = null
      this.listen(false)
      this.watch(null)
      this.measure()
      return
    }
    this.listen(true)
    if (heard.passage !== this.passage) {
      this.passage = heard.passage
      this.said = null
      // One that nobody asked for only takes the page along once it is in view.
      this.scrolledAt = heard.passage.asked ? null : Number.NEGATIVE_INFINITY
    }
    const elements = heard.passage.elements()
    if (!elements.length) {
      this.measure()
      return
    }
    const shown = shownText(elements, heard.passage.code, heard.passage.blocks)
    const from = heard.passage.shownFrom ?? 0
    // Drawn anew under a dash: the word before it lights up there.
    const said = (stays && this.said) || heard.word
    const place = this.align(heard.text, shown.value.slice(from)).shownAt(said.start, said.end)
    const word = place && rangeAt(shown, { start: place.start + from, end: place.end + from })
    if (!word) {
      // None of the page: a dash behind it has no word to go back to.
      if (!stays) this.said = null
      return
    }
    this.add('block', -2, blockAround(word))
    this.add('word', -1, word)
    this.watch(elements[0].closest<HTMLElement>('[data-message-list]'))
    this.word = word
    this.said = said
    this.goAlong(word)
    this.measure()
  }

  /** Keep the word in view, unless the person is somewhere else. */
  private goAlong(word: Range, asked = false) {
    const { scroller } = this
    if (!scroller || (!asked && performance.now() - this.hoveredAt < HOVER_HOLD_MS)) return
    // While an answer is written the list follows its end by itself.
    if (!asked && !this.passage?.asked && scroller.dataset.tailScroll !== 'paused') return
    const box = word.getClientRects()[0]
    if (!box) return
    const view = scroller.getBoundingClientRect()
    if (this.scrolledAt !== null) {
      if (performance.now() - this.scrolledAt < PAUSE_MS) return
      if (box.bottom < view.top || box.top > view.bottom) return
      this.scrolledAt = null
    }
    if (box.top >= view.top + view.height * BAND.top && box.bottom <= view.top + view.height * BAND.bottom) return
    this.ownScrollUntil = performance.now() + OWN_SCROLL_MS
    letGoOfTheEnd(scroller)
    scroller.scrollBy({
      top: box.top - (view.top + view.height * BAND.target),
      behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
    })
  }

  /** The message being read that a word of the page belongs to, and the place of the word in what is said. */
  private spokenAt(word: Range): { id: string; at: number } | null {
    for (const passage of this.reader.passages()) {
      const elements = passage.elements()
      if (!elements.some((element) => element.contains(word.startContainer))) continue
      const reading = this.reader.reading(passage.id)
      const shown = shownText(elements, passage.code, passage.blocks)
      const from = passage.shownFrom ?? 0
      const offset = offsetAt(shown, word.startContainer, word.startOffset)
      if (!reading || offset === null || offset < from) continue
      const at = this.align(reading.text, shown.value.slice(from)).spokenAt(offset - from)
      if (at !== null) return { id: passage.id, at }
    }
    return null
  }

  private onMove = (event: PointerEvent) => {
    if (event.pointerType === 'touch') return
    const word = wordUnder(event)
    this.setHover(word && this.isRead(word) ? word : null)
  }

  private isRead(word: Range): boolean {
    return this.reader.passages().some((passage) => passage.elements().some((element) => element.contains(word.startContainer)))
  }

  private setHover(word: Range | null) {
    const on = light('hover', 0)
    if (this.hover) on.delete(this.hover)
    this.hover = word
    if (word) on.add(word)
    this.hoveredAt = word ? performance.now() : Number.NEGATIVE_INFINITY
  }

  private onClick = (event: MouseEvent) => {
    clearTimeout(this.clicked)
    if (event.defaultPrevented || event.button !== 0 || event.detail > 1) return
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    if (window.getSelection()?.isCollapsed === false) return
    const word = wordUnder(event)
    const place = word && this.spokenAt(word)
    if (!place) return
    // A second click selects the word, and the reading stays where it is.
    this.clicked = setTimeout(() => {
      if (window.getSelection()?.isCollapsed === false) return
      this.scrolledAt = null
      this.reader.goTo(place.id, place.at)
    }, DOUBLE_CLICK_MS)
  }

  private listening = false
  private listen(on: boolean) {
    if (on === this.listening) return
    this.listening = on
    if (on) {
      document.addEventListener('pointermove', this.onMove, { passive: true })
      document.addEventListener('click', this.onClick)
      return
    }
    document.removeEventListener('pointermove', this.onMove)
    document.removeEventListener('click', this.onClick)
    clearTimeout(this.clicked)
    this.setHover(null)
  }

  private onScrolled = () => { this.scrolledAt = performance.now() }
  /** Not the turn that `letGoOfTheEnd` makes. */
  private onWheel = (event: WheelEvent) => { if (event.isTrusted) this.onScrolled() }
  /** A jump by one of the console's buttons, or the list that follows a new answer: whoever moved the page meant it. */
  private onAnyScroll = () => {
    if (performance.now() > this.ownScrollUntil) this.onScrolled()
    this.measure()
  }
  private onKey = (event: KeyboardEvent) => { if (SCROLL_KEYS.has(event.key)) this.onScrolled() }
  /** A press on the scroll bar is one on the list itself. */
  private onBar = (event: PointerEvent) => { if (event.target === this.scroller) this.onScrolled() }

  private watch(next: HTMLElement | null) {
    if (next === this.scroller) return
    this.scroller?.removeEventListener('scroll', this.onAnyScroll)
    this.scroller?.removeEventListener('wheel', this.onWheel)
    this.scroller?.removeEventListener('touchmove', this.onScrolled)
    this.scroller?.removeEventListener('keydown', this.onKey)
    this.scroller?.removeEventListener('pointerdown', this.onBar)
    this.scroller = next
    next?.addEventListener('scroll', this.onAnyScroll, { passive: true })
    next?.addEventListener('wheel', this.onWheel, { passive: true })
    next?.addEventListener('touchmove', this.onScrolled, { passive: true })
    next?.addEventListener('keydown', this.onKey)
    next?.addEventListener('pointerdown', this.onBar)
  }

  dispose() {
    this.off()
    clearTimeout(this.returning)
    this.clear()
    if (canLight()) this.listen(false)
    this.watch(null)
  }
}
