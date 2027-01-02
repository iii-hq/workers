import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Playable, PlaybackState } from '../lib/playback'
import { Alignment, wordAt } from './align'
import { pieces } from './pieces'
import { type Heard, type Passage, Reader, replyId, type Speaker } from './reader'
import { entryElements } from './shown'
import { estimateWords, givenWords, wordIndexAt } from './timing'

describe('when a word is spoken', () => {
  it('takes the times a voice gives, at their words', () => {
    const words = givenWords('Hi there, you.', [
      { text: 'Hi', start: 0, end: 0.2 }, { text: 'there,', start: 0.4, end: 1 }, { text: 'you.', start: 1.1, end: 1.5 },
    ])
    expect(words).toEqual([
      { start: 0, end: 2, startSeconds: 0 }, { start: 3, end: 9, startSeconds: 0.4 }, { start: 10, end: 14, startSeconds: 1.1 },
    ])
    expect(wordIndexAt(words!, 0.3)).toBe(0)
    expect(wordIndexAt(words!, 0.4)).toBe(1)
    expect(wordIndexAt(words!, 99)).toBe(2)
  })
  it('keeps a word whose spelling the voice was given otherwise', () => {
    expect(givenWords('Ask iii now.', [{ text: 'Ask', start: 0, end: 1 }, { text: 'triple-eye', start: 1, end: 2 }, { text: 'now.', start: 2, end: 3 }]))
      .toMatchObject([{ start: 0 }, { start: 4, end: 7, startSeconds: 1 }, { start: 8 }])
  })
  it('refuses times that cannot be this text', () => {
    for (const bad of [undefined, null, [], 'x', [{ text: 'Hi' }], [{ text: 'Hi', start: -1, end: 0 }],
      [{ text: 'Hi', start: 2, end: 3 }, { text: 'you', start: 1, end: 2 }], [{ text: 'Something', start: 0, end: 1 }]]) {
      expect(givenWords('Hi you there', bad)).toBeNull()
    }
  })
  it('guesses from the length of the sound when the voice gives none', () => {
    const words = estimateWords('One two. Three', 10)
    expect(words[0].startSeconds).toBe(0)
    expect(words.map((word) => word.start)).toEqual([0, 4, 9])
    // The full stop is a pause, so "Three" begins later than its letters alone would say.
    expect(words[2].startSeconds).toBeGreaterThan(6)
    expect(words[2].startSeconds).toBeLessThan(10)
    expect(estimateWords('', 3)).toEqual([])
  })
})

describe('what is said and what is shown', () => {
  const at = (alignment: Alignment, word: string, from = 0) => {
    const start = alignment.text.indexOf(word, from)
    const place = alignment.shownAt(start, start + word.length)
    return place && alignment.shown.slice(place.start, place.end)
  }
  it('finds each of two equal words at its own place', () => {
    const shown = 'the cat and the dog'
    const alignment = new Alignment(shown, shown)
    expect(alignment.shownAt(0, 3)).toEqual({ start: 0, end: 3 })
    expect(alignment.shownAt(12, 15)).toEqual({ start: 12, end: 15 })
  })
  it('goes on behind text that is not read', () => {
    const alignment = new Alignment('Run this. Then look at it.', 'Run this.\nnpm install the thing\nnpm test and more and more\nThen look at it.')
    expect(at(alignment, 'Then')).toBe('Then')
    expect(at(alignment, 'it.')).toBe('it.')
  })
  it('shows a link that is said by its name as a whole', () => {
    const alignment = new Alignment('See github.com for the rest of it.', 'See https://github.com/acme/shop/pull/7 for the rest of it.')
    expect(at(alignment, 'github.com')).toBe('https://github.com/acme/shop/pull/7')
    expect(at(alignment, 'rest')).toBe('rest')
  })
  it('lights nothing for words that are not on the page yet', () => {
    const alignment = new Alignment('One two three four five six.', 'One two')
    expect(at(alignment, 'two')).toBe('two')
    expect(at(alignment, 'five')).toBeNull()
  })
  it('knows what is said from a place on the page', () => {
    const alignment = new Alignment('Run this. Then look.', 'Run this.\nnpm test\nThen look.')
    expect(alignment.spokenAt(4)).toBe(4)
    // From the code that is not read, the next word that is.
    expect(alignment.spokenAt(alignment.shown.indexOf('npm'))).toBe(alignment.text.indexOf('Then'))
    expect(alignment.spokenAt(alignment.shown.length)).toBeNull()
  })
  it('knows what is said by another name from where it stands', () => {
    const text = 'Open retry.ts then continue reading.'
    const shown = 'Open src/sync/retry.ts then continue reading.'
    const alignment = new Alignment(text, shown)
    expect(alignment.spokenAt(shown.indexOf('src'))).toBe(text.indexOf('retry'))
    expect(alignment.spokenAt(shown.indexOf('then'))).toBe(text.indexOf('then'))
    // At either end of the text as well.
    expect(new Alignment('example.com has it.', 'https://example.com/plans has it.').spokenAt(0)).toBe(0)
    const last = new Alignment('It is on example.com', 'It is on https://example.com/plans')
    expect(last.spokenAt(last.shown.indexOf('https'))).toBe(last.text.indexOf('example'))
    // A block of code is not said: the word behind it.
    const code = new Alignment('Run this. Then stop.', 'Run this.\nnpm test\nThen stop.')
    expect(code.spokenAt(code.shown.indexOf('npm'))).toBe(code.text.indexOf('Then'))
  })
  it('stays quick over a long answer that differs all the way', () => {
    const long = (word: string) => Array.from({ length: 20_000 }, (_, i) => `${word}${i % 977}`).join(' ')
    const began = performance.now()
    new Alignment(long('a'), long('b'))
    expect(performance.now() - began).toBeLessThan(5_000)
  })
  it('takes the word at a place, and the next one from a space', () => {
    expect(wordAt('one two', 1)).toEqual({ start: 0, end: 3 })
    expect(wordAt('one two', 3)).toEqual({ start: 4, end: 7 })
  })
})

describe('clips of whole sentences', () => {
  it('begins with one sentence and packs the others', () => {
    expect(pieces('One. Two two. Three three. Four.', 22)).toEqual([
      { start: 0, text: 'One.' }, { start: 5, text: 'Two two. Three three.' }, { start: 27, text: 'Four.' },
    ])
  })
  it('does not charge a clip for whitespace left between clips', () => {
    expect(pieces('  Hi.  \n  Two two.   Next.', 8)).toEqual([
      { start: 2, text: 'Hi.' }, { start: 10, text: 'Two two.' }, { start: 21, text: 'Next.' },
    ])
    expect(pieces('Go.  😀😀', 2, 3)).toEqual([{ start: 5, text: '😀😀' }])
  })
  it('begins in the middle, and loses nothing', () => {
    const text = 'One two three. Four five.'
    expect(pieces(text, 600, 4)).toEqual([{ start: 4, text: 'two three.' }, { start: 15, text: 'Four five.' }])
    expect(pieces(text, 600, text.length)).toEqual([])
  })
  it('never makes one longer than the limit, nor cuts a character', () => {
    const text = `${'word '.repeat(50)}${'x'.repeat(30)}😀${'y'.repeat(30)}`
    const cut = pieces(text, 31)
    // As the voice counts them.
    expect(cut.every((piece) => [...piece.text].length <= 31)).toBe(true)
    expect(cut.every((piece) => text.startsWith(piece.text, piece.start))).toBe(true)
    expect(cut.map((piece) => piece.text).join('').replace(/\s/g, '')).toBe(text.replace(/\s/g, ''))
    expect(cut.some((piece) => /^[\uDC00-\uDFFF]|[\uD800-\uDBFF]$/.test(piece.text))).toBe(false)
  })
  it('takes an emoji for one character, also where one is the limit', () => {
    expect(pieces('😀😀', 1).map((piece) => piece.text)).toEqual(['😀', '😀'])
    expect(pieces('😀😀', 2)).toHaveLength(1)
  })
})

/** A speaker that plays what it is given as soon as it is made, on a clock the test moves. */
class FakeSpeaker implements Speaker {
  state: PlaybackState = { phase: 'idle' }
  queue: Array<() => Promise<Playable>> = []
  now: Playable | null = null
  seconds = 0
  sought: number[] = []
  private listeners = new Set<() => void>()
  private set(phase: 'idle' | 'loading' | 'speaking') { this.state = { phase }; for (const listener of this.listeners) listener() }
  getState = () => this.state
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  playing = () => this.now && this.state.phase === 'speaking'
    ? { response: this.now, seconds: this.seconds, duration: Number.NaN, rate: 1, moving: true } : null
  seek = (seconds: number) => { this.sought.push(seconds); this.at(seconds) }
  resume = () => { if (this.state.phase === 'paused') this.set('speaking') }
  stop = () => { this.queue = []; this.now = null; this.set('idle') }
  enqueue = (make: () => Promise<Playable>) => { this.queue.push(make); if (this.state.phase === 'idle') void this.next() }
  play = async (make: () => Promise<Playable>) => { this.stop(); this.queue.push(make); await this.next() }
  next = async () => {
    const make = this.queue.shift()
    this.now = null
    if (!make) { this.set('idle'); return }
    this.set('loading')
    this.now = await make()
    this.seconds = 0
    this.set('speaking')
  }
  at(seconds: number) { this.seconds = seconds; for (const listener of this.listeners) listener() }
}

const TEXT = 'One two. Three four five. Six.'
const passage = (id = 'entry'): Passage => ({ id, session: 'chat', elements: () => [], asked: true })
function rig(words?: (text: string) => unknown) {
  const speaker = new FakeSpeaker()
  const prepare = vi.fn(async (text: string) => ({ text, max_chunk_chars: 600 }))
  const speak = vi.fn(async (text: string): Promise<Playable> => ({ audio_base64: 'x', duration_secs: 10, words: words?.(text) }))
  const asked: boolean[] = []
  const reader = new Reader(speaker, { prepare, speak: (text, wanted) => { asked.push(wanted); return speak(text) } })
  const off = reader.attach()
  const heard = () => { const now: Heard | null = reader.getHeard(); return now && now.text.slice(now.word.start, now.word.end) }
  return { speaker, prepare, speak, asked, reader, heard, off }
}
/** One word a second. */
const timed = (text: string) => text.split(/\s+/).map((word, index) => ({ text: word, start: index, end: index + 1 }))

describe('the reader', () => {
  beforeEach(() => { vi.useFakeTimers() })
  afterEach(() => { vi.useRealTimers() })

  it('says which word is heard, through every clip', async () => {
    const { speaker, reader, heard, speak } = rig(timed)
    await reader.readMessage(passage(), TEXT)
    expect(speak.mock.calls).toEqual([['One two.']])
    expect(heard()).toBe('One')
    speaker.at(1)
    expect(heard()).toBe('two.')
    const next = speaker.next()
    // While the next one is made, the last word stays lit.
    expect(heard()).toBe('two.')
    await next
    expect(speak).toHaveBeenLastCalledWith('Three four five. Six.')
    expect(heard()).toBe('Three')
    speaker.at(3)
    expect(heard()).toBe('Six.')
    await speaker.next()
    expect(heard()).toBeNull()
  })
  it('wakes by itself when the next word begins', async () => {
    const { speaker, reader, heard } = rig(timed)
    await reader.readMessage(passage(), TEXT)
    speaker.seconds = 1
    await vi.advanceTimersByTimeAsync(1_000)
    expect(heard()).toBe('two.')
  })
  it('goes to a word in the clip when the voice said when it comes', async () => {
    const { speaker, reader, heard, speak } = rig(timed)
    await reader.readMessage(passage(), TEXT)
    await speaker.next()
    reader.goTo('entry', TEXT.indexOf('five'))
    expect(speaker.sought).toEqual([2])
    expect(heard()).toBe('five.')
    expect(speak).toHaveBeenCalledTimes(2)
  })
  it('reads on from a word when its time is only a guess', async () => {
    const { speaker, reader, heard, speak } = rig()
    await reader.readMessage(passage(), TEXT)
    reader.goTo('entry', TEXT.indexOf('four'))
    expect(speaker.sought).toEqual([])
    // Lit before its sound is there.
    expect(heard()).toBe('four')
    await vi.advanceTimersByTimeAsync(0)
    expect(speak).toHaveBeenLastCalledWith('four five.')
    expect(heard()).toBe('four')
    await speaker.next()
    expect(speak).toHaveBeenLastCalledWith('Six.')
  })
  it('begins at a marked place, and can go back before it', async () => {
    const { reader, heard, speak } = rig(timed)
    await reader.readMessage(passage(), TEXT, (said) => said.indexOf('four'))
    expect(speak).toHaveBeenLastCalledWith('four five.')
    expect(heard()).toBe('four')
    reader.goTo('entry', 0)
    await vi.advanceTimersByTimeAsync(0)
    expect(speak).toHaveBeenLastCalledWith('One two.')
    // A place that is not read at all: from the beginning.
    await reader.readMessage(passage(), TEXT, () => null)
    expect(speak).toHaveBeenLastCalledWith('One two.')
  })
  it('goes back to what was heard already', async () => {
    const { speaker, reader, speak } = rig(timed)
    await reader.readMessage(passage(), TEXT)
    await speaker.next()
    reader.goTo('entry', 0)
    await vi.advanceTimersByTimeAsync(0)
    expect(speak).toHaveBeenLastCalledWith('One two.')
    expect(speaker.queue).toHaveLength(1)
  })
  it('goes by the length of its own reading, not by one that was given up', async () => {
    const { reader, prepare, speak } = rig(timed)
    let late!: (value: { text: string; max_chunk_chars: number }) => void
    prepare.mockImplementationOnce(() => new Promise((resolve) => { late = resolve }))
    const first = reader.readMessage(passage('a'), 'Given up.')
    await vi.advanceTimersByTimeAsync(0)
    prepare.mockResolvedValueOnce({ text: 'One two. Three four.', max_chunk_chars: 8 })
    await reader.readMessage(passage('b'), 'One two. Three four.')
    late({ text: 'Given up.', max_chunk_chars: 600 })
    await first.catch(() => undefined)
    reader.goTo('b', 4)
    await vi.advanceTimersByTimeAsync(0)
    expect(speak.mock.calls.every(([text]) => text.length <= 8)).toBe(true)
  })
  it('takes a long text in the shortest clips', async () => {
    const { reader, prepare, heard } = rig(timed)
    const text = 'a'.repeat(150_000)
    prepare.mockResolvedValueOnce({ text, max_chunk_chars: 1 })
    await reader.readMessage(passage(), text)
    expect(heard()).toBe('a')
    reader.goTo('entry', 1)
    await vi.advanceTimersByTimeAsync(0)
    expect(reader.getHeard()?.word.start).toBe(1)
  })
  it('follows a message that is still written, and the one after it', async () => {
    const { speaker, reader, heard, speak } = rig(timed)
    reader.grow(passage('a'), 'One. ', 600)
    reader.next('One.')
    reader.grow(passage('a'), 'One. One. ', 600)
    reader.next('One.')
    reader.grow(passage('b'), 'Two.', 600)
    reader.next('Two.')
    await vi.advanceTimersByTimeAsync(0)
    expect(reader.getHeard()).toMatchObject({ passage: { id: 'a' }, word: { start: 0 } })
    await speaker.next()
    // The same word again is the second one.
    expect(reader.getHeard()).toMatchObject({ passage: { id: 'a' }, word: { start: 5 } })
    await speaker.next()
    expect(reader.getHeard()).toMatchObject({ passage: { id: 'b' }, word: { start: 0 } })
    reader.goTo('a', 5)
    await vi.advanceTimersByTimeAsync(0)
    expect(heard()).toBe('One.')
    expect(speaker.queue).toHaveLength(1)
    await speaker.next()
    expect(speak).toHaveBeenLastCalledWith('Two.')
  })
  it('tells the voice whether somebody asked, or a voice chat goes on', async () => {
    const { reader, asked } = rig(timed)
    await reader.readMessage(passage(), 'One.')
    reader.stop()
    reader.grow({ ...passage('a'), asked: false }, 'Two. Three.', 600)
    reader.next('Two.')
    reader.next('Not in it.')
    await vi.advanceTimersByTimeAsync(0)
    expect(asked).toEqual([true, false])
  })
  it('keeps what is still written behind all that a click reads again', async () => {
    const { speaker, reader, speak } = rig(timed)
    const sentences = ['One a.', 'Two b.', 'Three c.', 'Four d.']
    let text = ''
    for (const sentence of sentences) {
      text += `${sentence} `
      reader.grow(passage('a'), text, 7)
      reader.next(sentence)
    }
    await vi.advanceTimersByTimeAsync(0)
    // The first one is over: its sound has to be made again.
    await speaker.next()
    speak.mockClear()
    reader.goTo('a', 0)
    reader.grow(passage('a'), `${text}Five e.`, 7)
    reader.next('Five e.')
    await vi.advanceTimersByTimeAsync(0)
    for (let i = 0; i < 9 && speaker.state.phase !== 'idle'; i++) await speaker.next()
    expect(speak.mock.calls.flat().join(' ')).toBe('One a. Two b. Three c. Four d. Five e.')
  })
  it('goes ahead to a word whose sentence is still written, and reads it once', async () => {
    const { speaker, reader, heard, speak } = rig(timed)
    reader.grow(passage('a'), 'One. Two more', 600)
    reader.next('One.')
    await vi.advanceTimersByTimeAsync(0)
    reader.goTo('a', 9)
    expect(heard()).toBe('more')
    expect(speaker.state.phase).toBe('idle')
    speak.mockClear()
    reader.grow(passage('a'), 'One. Two more words. Three.', 600)
    reader.next('Two more words.')
    reader.next('Three.')
    await vi.advanceTimersByTimeAsync(0)
    expect(reader.getHeard()).toMatchObject({ word: { start: 9 } })
    await speaker.next()
    expect(speak.mock.calls).toEqual([['more words.'], ['Three.']])
    // Back again: nothing is left out any more.
    reader.goTo('a', 0)
    await vi.advanceTimersByTimeAsync(0)
    expect(speak).toHaveBeenLastCalledWith('One.')
    await speaker.next()
    expect(speak).toHaveBeenLastCalledWith('Two more words. Three.')
  })
  it('asks for the sound of a word that the voice gave no time for', async () => {
    const { speaker, reader, speak } = rig(() => ['One', 'three', 'four', 'five.'].map((text, index) => ({ text, start: index })))
    await reader.readMessage(passage(), 'One two three four five.')
    reader.goTo('entry', 4)
    expect(speaker.sought).toEqual([])
    await vi.advanceTimersByTimeAsync(0)
    expect(speak).toHaveBeenLastCalledWith('two three four five.')
  })
  it('queues a very long answer piece by piece, to its end', async () => {
    const { speaker, reader, speak } = rig(timed)
    const long = Array.from({ length: 400 }, (_, i) => `Sentence number ${i} ${'x'.repeat(560)}.`).join(' ')
    await reader.readMessage(passage(), long)
    for (let i = 0; i < 400 && speaker.state.phase !== 'idle'; i++) {
      expect(speaker.queue.length).toBeLessThanOrEqual(1)
      await speaker.next()
    }
    expect(speak.mock.calls.at(-1)?.[0]).toContain('number 399')
  })
  it('keeps to the longest clip the voice takes, also after a click in a voice chat', async () => {
    const { reader, speak } = rig()
    const text = 'Some words. '.repeat(20)
    reader.grow(passage('a'), text, 60)
    reader.next(text.trim())
    await vi.advanceTimersByTimeAsync(0)
    reader.goTo('a', 24)
    await vi.advanceTimersByTimeAsync(0)
    expect(speak.mock.lastCall?.[0].length).toBeLessThanOrEqual(60)
  })
  it('reads a chunk as part of the message it belongs to, not of the one that began last', async () => {
    const { reader, speaker } = rig(timed)
    reader.grow(passage('a'), 'One. ', 600)
    reader.next('One.')
    reader.grow(passage('b'), 'Two. ', 600)
    reader.next('Two.')
    reader.grow(passage('a'), 'One. More.', 600)
    reader.next('More.')
    await vi.advanceTimersByTimeAsync(0)
    await speaker.next(); await speaker.next()
    expect(reader.getHeard()).toMatchObject({ passage: { id: 'a' }, word: { start: 5 } })
  })
  it('knows a reply by its message and its text, and lights it where it is drawn now', async () => {
    const { reader } = rig(timed)
    const id = replyId('entry', ` ${TEXT}\n`)
    expect(id).toBe(replyId('entry', TEXT))
    await reader.readMessage(passage(id), TEXT)
    const elements = () => []
    reader.drawnBy('another', elements)
    expect(reader.getHeard()?.passage.elements).not.toBe(elements)
    reader.drawnBy(id, elements)
    expect(reader.getHeard()?.passage.elements).toBe(elements)
  })
  it('tells once that a reply is drawn by other elements, also when no word comes', async () => {
    const { reader } = rig(timed)
    await reader.readMessage(passage('a'), TEXT)
    const told = vi.fn()
    reader.subscribe(told)
    const [first, second] = [{}, {}] as HTMLElement[]
    for (const element of [first, first, second, second]) reader.drawnBy('a', () => [element])
    expect(told).toHaveBeenCalledTimes(2)
    reader.drawnBy('another', () => [first])
    expect(told).toHaveBeenCalledTimes(2)
  })
  it('forgets everything when it is stopped, also while the text is prepared', async () => {
    const { reader, heard, speak, prepare } = rig(timed)
    let ready!: () => void
    prepare.mockImplementationOnce((text) => new Promise((resolve) => { ready = () => resolve({ text, max_chunk_chars: 600 }) }))
    const reading = reader.readMessage(passage(), TEXT).catch(() => {})
    expect(reader.now()?.session).toBe('chat')
    reader.stop()
    expect(reader.now()).toBeNull()
    ready()
    await reading
    expect(speak).not.toHaveBeenCalled()
    expect(heard()).toBeNull()
    expect(reader.passages()).toEqual([])
  })
  it('reads what has no words of its own time and length without lighting', async () => {
    const { reader, heard, speak } = rig()
    speak.mockResolvedValueOnce({ audio_base64: 'x' })
    await reader.readMessage(passage(), 'One.')
    expect(heard()).toBeNull()
  })
})

describe('what shows a message', () => {
  afterEach(() => vi.unstubAllGlobals())
  /** A pane with this chat, and the entries it has drawn. */
  const pane = (name: string, seen: boolean, entries: string[]) => ({
    getClientRects: () => (seen ? [1] : []),
    querySelectorAll: () => entries.map((id) => ({ dataset: { messageRow: `${id}:0` }, querySelectorAll: () => [`${name} ${id}`] })),
  })
  const shows = (id: string, ...panes: object[]) => {
    vi.stubGlobal('CSS', { escape: (text: string) => text })
    vi.stubGlobal('getComputedStyle', () => ({ visibility: 'visible' }))
    vi.stubGlobal('document', { querySelectorAll: () => panes })
    return entryElements('chat', id)
  }
  it('is the pane that has it, the one that is seen first', () => {
    expect(shows('b', pane('left', true, ['a']), pane('right', true, ['b']))).toEqual(['right b'])
    expect(shows('a', pane('behind', false, ['a']), pane('front', true, ['a']))).toEqual(['front a'])
    expect(shows('a', pane('behind', false, ['a']))).toEqual(['behind a'])
    expect(shows('c', pane('left', true, ['a']))).toEqual([])
  })
})
