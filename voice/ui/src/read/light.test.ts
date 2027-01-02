// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Lights } from './light'
import type { Heard, Passage, Reader } from './reader'
import { offsetAt, rangeAt, selectionPlace, shownText, wordUnder } from './shown'

const SAID = 'One two three. Four five. — Six.'
/** Where a word is on the page: jsdom lays nothing out. */
let boxes: Record<string, { top: number; bottom: number } | undefined> = {}
const lightsInUse: Lights[] = []
let caret: { offsetNode: Node; offset: number } | null = null
const box = (range: Range) => ({ left: 0, right: 100, top: 400, bottom: 420, height: 20, width: 100, ...boxes[range.toString().replace('.', '')] })

beforeEach(() => {
  boxes = {}
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  vi.stubGlobal('Highlight', class extends Set { priority = 0 })
  vi.stubGlobal('CSS', { highlights: new Map(), escape: (text: string) => text })
  vi.stubGlobal('matchMedia', () => ({ matches: false }))
  Object.assign(Range.prototype, { getClientRects(this: Range) { return [box(this)] }, getBoundingClientRect(this: Range) { return box(this) } })
  Object.assign(document, { caretPositionFromPoint: () => caret })
})
afterEach(() => {
  for (const lights of lightsInUse.splice(0)) lights.dispose()
  caret = null
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const textOf = (selector: string) => document.querySelector(selector)!.firstChild as Text
const lit = (name: string) => [...((CSS.highlights as unknown as Map<string, Set<Range>>).get(`voice-read-${name}`) ?? [])].map(String)

/** A chat of 1000 pixels that shows a reply, and a reader the test speaks for. */
function rig({ asked = true, claims = true } = {}, reply?: Passage, text = SAID) {
  document.body.innerHTML = `<section data-message-list data-tail-scroll="following">
    <p id="said">${SAID}</p><p><a id="link" href="#x">Four</a></p><pre id="code">Four</pre></section>`
  const list = document.querySelector<HTMLElement>('[data-message-list]')!
  list.getBoundingClientRect = () => ({ top: 0, bottom: 1_000, height: 1_000 }) as DOMRect
  const scrolled = vi.fn()
  list.scrollBy = scrolled as never
  const order: string[] = []
  list.addEventListener('iii:stop-following', (event) => { order.push('asked'); if (claims) event.preventDefault() })
  list.addEventListener('wheel', () => order.push('wheel'))
  let passage: Passage = reply ?? { id: 'reply', session: 'chat', elements: () => [document.querySelector<HTMLElement>('#said')!], asked }
  let heard: Heard | null = null
  let paint = () => {}
  const goTo = vi.fn()
  const reader = {
    getHeard: () => heard, subscribe: (listener: () => void) => { paint = listener; return () => {} },
    passages: () => (heard ? [passage] : []), reading: () => ({ passage, text }), goTo,
  } as unknown as Reader
  const lights = new Lights(reader)
  lightsInUse.push(lights)
  const hear = (word: string | null, from = 0) => {
    const start = word ? text.indexOf(word, from) : 0
    heard = word ? { passage, text, word: { start, end: start + word.length } } : null
    paint()
  }
  const click = (selector: string, offset: number, detail = 1) => {
    caret = { offsetNode: textOf(selector), offset }
    document.querySelector(selector)!.dispatchEvent(new MouseEvent('click', { bubbles: true, detail, clientX: 10, clientY: 410 }))
  }
  const another = () => { passage = { ...passage, id: 'another' } }
  return { list, scrolled, order, goTo, hear, click, lights, another }
}

describe('the light', () => {
  it('is on the word that is heard and its paragraph, and goes out with the reading', () => {
    const { hear } = rig()
    hear('two')
    expect([lit('word'), lit('block')]).toEqual([['two'], [SAID]])
    hear('Four')
    expect(lit('word')).toEqual(['Four'])
    hear(null)
    expect([lit('word'), lit('block')]).toEqual([[], []])
  })
  it('cancels a pending click and ignores later clicks after disposal', () => {
    const { hear, click, goTo, lights } = rig()
    hear('One')
    click('#said', 5)
    lights.dispose()
    vi.advanceTimersByTime(300)
    click('#said', 5)
    vi.advanceTimersByTime(300)
    expect(goTo).not.toHaveBeenCalled()
    expect(lit('word')).toEqual([])
  })
  it('keeps repeated words in their own blocks as the chat unmounts rows', () => {
    const blocks = [{ id: 'reply:0', text: 'Read this.' }, { id: 'reply:2', text: 'Read this.' }]
    const text = blocks.map((block) => block.text).join('\n')
    const second = text.lastIndexOf('Read')
    const elements = () => [...document.querySelectorAll<HTMLElement>('[data-reply-prose]')]
    const { hear, click, goTo, list } = rig({}, { id: 'reply', session: 'chat', asked: true, elements, blocks }, text)
    const first = '<p data-reply-prose="reply:0">Read this.</p>'
    list.innerHTML = '<p id="second" data-reply-prose="reply:2">Read this.</p>'
    // The first row has never been drawn.
    hear('Read')
    expect(lit('word')).toEqual([])
    hear('Read', second)
    expect(lit('word')).toEqual(['Read'])
    list.insertAdjacentHTML('afterbegin', first)
    hear('this')
    expect(lit('word')).toEqual(['this.'])
    elements()[0].remove()
    hear('this')
    expect(lit('word')).toEqual([])
    click('#second', 1)
    vi.advanceTimersByTime(300)
    expect(goTo).toHaveBeenCalledExactlyOnceWith('reply', second)
    list.insertAdjacentHTML('afterbegin', first)
    elements()[1].remove()
    hear('Read', second)
    expect(lit('word')).toEqual([])
  })
  it('takes the page along once the word leaves the middle, and asks the chat to stay there', () => {
    const { hear, scrolled, order } = rig()
    hear('two')
    expect(scrolled).not.toHaveBeenCalled()
    boxes.three = { top: 900, bottom: 920 }
    hear('three')
    expect(scrolled).toHaveBeenCalledExactlyOnceWith({ top: 500, behavior: 'smooth' })
    expect(order).toEqual(['asked'])
  })
  it('turns the wheel for a console that does not know the question', () => {
    const { hear, order } = rig({ claims: false })
    boxes.two = { top: 900, bottom: 920 }
    hear('two')
    expect(order).toEqual(['asked', 'wheel'])
  })
  it('leaves the page alone after somebody scrolled, until the word is back in view', () => {
    const { hear, list, scrolled } = rig()
    hear('One')
    vi.advanceTimersByTime(10)
    list.dispatchEvent(new Event('scroll'))
    boxes.two = { top: 900, bottom: 920 }
    hear('two')
    vi.advanceTimersByTime(3_100)
    boxes.three = { top: 1_400, bottom: 1_420 }
    hear('three')
    expect(scrolled).not.toHaveBeenCalled()
    hear('two')
    expect(scrolled).toHaveBeenCalledOnce()
  })
  it('does not take the page along for an answer that nobody asked for while the chat follows its end', () => {
    const { hear, list, scrolled } = rig({ asked: false })
    boxes.two = { top: 900, bottom: 920 }
    hear('two')
    expect(scrolled).not.toHaveBeenCalled()
    expect(list.dataset.tailScroll).toBe('following')
  })
  it('lights nothing for a dash at the beginning of another message, wherever the last one ended', () => {
    const { hear, another } = rig()
    hear('five')
    hear(null)
    another()
    hear('—')
    hear('—')
    expect(lit('word')).toEqual([])
  })
  it('goes to the new place of its word while a dash is heard, when the reply is drawn anew', () => {
    const { hear } = rig()
    hear('five')
    hear('—')
    expect(lit('word')).toEqual(['five.'])
    const again = document.createElement('p')
    again.id = 'said'
    again.textContent = SAID
    document.querySelector('#said')!.replaceWith(again)
    hear('—')
    expect(lit('word')).toEqual(['five.'])
    expect([...(CSS.highlights as unknown as Map<string, Set<Range>>).get('voice-read-word')!][0].startContainer).toBe(again.firstChild)
  })
})

describe('a click on a word', () => {
  it('reads on from there, once it is no double click', () => {
    const { hear, click, goTo } = rig()
    hear('One')
    click('#said', SAID.indexOf('Four') + 2)
    expect(goTo).not.toHaveBeenCalled()
    vi.advanceTimersByTime(300)
    expect(goTo).toHaveBeenCalledExactlyOnceWith('reply', SAID.indexOf('Four'))
  })
  it('selects the word when it is a double click, and reads nothing', () => {
    const { hear, click, goTo } = rig()
    hear('One')
    click('#said', 5)
    click('#said', 5, 2)
    vi.advanceTimersByTime(300)
    expect(goTo).not.toHaveBeenCalled()
  })
  it('stays what it was on a link and in code, and while nothing is read', () => {
    const { hear, click, goTo } = rig()
    click('#said', 5)
    hear('One')
    click('#link', 1)
    click('#code', 1)
    vi.advanceTimersByTime(300)
    expect(goTo).not.toHaveBeenCalled()
  })
})

describe('the text of a message', () => {
  const root = (html: string) => {
    document.body.innerHTML = html
    return document.body.firstElementChild as HTMLElement
  }
  it('is what is heard of it, each block on a line of its own', () => {
    const element = root(`<div><p>Run <code>npm test</code> now.<button>Copy</button></p><pre>let x</pre>
      <p>See <button class="chat-inline-file-button">retry.ts</button><svg><text>icon</text></svg></p></div>`)
    expect(shownText([element]).value.replace(/\s*\n\s*/g, '\n').trim()).toBe('Run npm test now.\nSee retry.ts')
    expect(shownText([element], true).value).toContain('let x')
    const blocks = root('<div><div data-code-block><pre>one</pre></div><div data-code-block><pre>two</pre></div></div>')
    expect(shownText([blocks], true).value).toBe('one\ntwo')
  })
  it('leads from a place in it to the page and back, also across elements', () => {
    const shown = shownText([root('<div><p>One <b>two</b> three.</p><p>Four.</p></div>')])
    const start = shown.value.indexOf('two three')
    const range = rangeAt(shown, { start, end: start + 'two three'.length })!
    expect(range.toString()).toBe('two three')
    expect(offsetAt(shown, range.startContainer, range.startOffset)).toBe(start)
    // What is not heard leads to the first text behind it.
    const silent = root('<div><p>One.</p><pre>code</pre><p>Two.</p></div>')
    const text = shownText([silent])
    expect(offsetAt(text, silent.querySelector('pre')!.firstChild!, 2)).toBe(text.value.indexOf('Two'))
  })
  it('knows the word under the pointer, and none beside it', () => {
    root('<p>One two, three</p>')
    const under = (offset: number, clientY = 410) => {
      caret = { offsetNode: textOf('p'), offset }
      const event = new MouseEvent('click', { clientX: 10, clientY })
      Object.defineProperty(event, 'target', { value: document.querySelector('p') })
      return wordUnder(event)?.toString() ?? null
    }
    expect(under(5)).toBe('two,')
    expect(under(5, 900)).toBeNull()
  })
  it('takes a selection within one message, and none that goes into another', () => {
    document.body.innerHTML = `<div data-chat-session-id="chat">
      <div data-message-row="a:0"><div class="chat-prose"><p id="a">One two</p></div></div>
      <div data-message-row="b:0"><div class="chat-prose"><p id="b">Three</p></div></div></div>`
    const select = (from: string, to: string) => {
      const range = document.createRange()
      range.setStart(textOf(from), 1)
      range.setEnd(textOf(to), 3)
      const selection = window.getSelection()!
      selection.removeAllRanges()
      selection.addRange(range)
      return selectionPlace(selection)
    }
    expect(select('#a', '#b')).toBeNull()
    expect(select('#b', '#b')).toMatchObject({ id: 'selection b:0' })
    // Marked code is read like the rest: the place is in it, and not behind it.
    document.querySelector('#b')!.insertAdjacentHTML('beforebegin', '<pre id="code">One two</pre>')
    const place = select('#code', '#b')!
    expect(shownText(place.elements(), place.code).value.slice(place.shownFrom)).toMatch(/^ne two/)
  })
})
