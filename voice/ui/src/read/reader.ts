/**
 * Reads messages aloud and knows which word is heard. A message is read in
 * clips of whole sentences, one made ahead, so the first is heard soon and a
 * long answer has no limit. A place in it can be gone to: within the clip when
 * the voice said when its words come, else by reading on from that word.
 */

import type { PreparedSpeech, ReplyBlock } from '../lib/streaming-speech'
import type { Clip, Playable, PlaybackState, Playing } from '../lib/playback'
import { type TextRange, wordAt } from './align'
import { pieces } from './pieces'
import { estimateWords, givenWords, type TimedWord, wordIndexAt, WORD_START_TOLERANCE_SECONDS } from './timing'

/** What the reader needs of `BrowserPlayback`. */
export interface Speaker {
  play(synthesize: () => Promise<Playable>): Promise<void>
  enqueue(synthesize: () => Promise<Playable>): void
  stop(): void
  getState(): PlaybackState
  playing(): Playing | null
  seek(seconds: number): void
  /** Goes on after a pause; nothing otherwise. */
  resume(): void
  subscribe(listener: () => void): () => void
}

/** A message that is read, or a passage of one. */
export interface Passage {
  id: string
  /** The chat it is in. */
  session: string
  /** The elements that show it now; none while its row is out of the page. */
  elements(): HTMLElement[]
  /** Every text of a multi-block reply, including rows outside the viewport. */
  blocks?: ReplyBlock[]
  /** Where in their text it begins, for a passage somebody selected. */
  shownFrom?: number
  /** Its blocks of code are read too. */
  code?: boolean
  /** Bring it back onto the page, where the console can. */
  reveal?(): void
  /** A person asked for it, so the page goes along with it from the start. */
  asked: boolean
}

/**
 * One text of an entry, which can hold several. The console's own `textId` is
 * numbered anew when a chat is read again; the entry and what it says stay.
 */
export const replyId = (messageId: string, text: string): string => `${messageId}\n${text.trim()}`

interface Said extends Passage {
  /** All that is said of it, as far as it is known. */
  text: string
  /** How much of `text` was given to the speaker. */
  queued: number
  /** What drew it when somebody last said so. */
  drawn?: HTMLElement[]
  /** Somebody clicked a word that was not given to it yet: what comes before that is left out. */
  skipTo?: number
}

/** The word that is heard, in what is said of `passage`. */
export interface Heard {
  passage: Passage
  text: string
  word: TextRange
}

export class Reader {
  private said: Said[] = []
  /** Asked for, while its text is prepared. */
  private asked: Passage | null = null
  private limit = 240
  private run = 0
  /** The message that grew last. */
  private growing: string | null = null
  private timer: ReturnType<typeof setTimeout> | undefined
  private heard: Heard | null = null
  private words: { of: Playable; list: TimedWord[]; exact: boolean } | null = null
  /** The speaker is silent only because the reading goes on somewhere else. */
  private going = false
  /** Clips behind the one that was given to the speaker last. */
  private waiting: Array<() => Promise<Playable>> = []
  /** The speaker has one that it did not ask for yet. */
  private given = false
  private readonly listeners = new Set<() => void>()

  constructor(
    private readonly speaker: Speaker,
    private readonly voice: {
      prepare(text: string, complete: boolean): Promise<PreparedSpeech>
      /** `asked`: somebody wants to hear it; else it is an answer in a voice chat. */
      speak(text: string, asked: boolean): Promise<Playable>
    },
  ) {}

  /** Follow the speaker, until the answer is called. */
  attach(): () => void {
    const off = this.speaker.subscribe(this.follow)
    return () => {
      off()
      clearTimeout(this.timer)
      this.said = []
      this.hear(null)
    }
  }

  getHeard = (): Heard | null => this.heard
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  /**
   * Read a message, given as Markdown, from its beginning or from what `start`
   * finds in the text that is said. All of it is known, so a click can go back
   * before the start.
   */
  readMessage(passage: Passage, markdown: string, start?: (said: string) => number | null): Promise<void> {
    return this.read(passage, async () => {
      const { text, max_chunk_chars: limit } = await this.voice.prepare(markdown, true)
      return { text, limit }
    }, start)
  }

  /** Read text that stands on the page as it is said. */
  readText(passage: Passage, text: string): Promise<void> {
    // Asked only for the length of a clip, which the settings say.
    return this.read(passage, async () => ({ text, limit: (await this.voice.prepare('', true)).max_chunk_chars }))
  }

  private read(passage: Passage, prepare: () => Promise<{ text: string; limit: number }>, start?: (said: string) => number | null): Promise<void> {
    this.stop()
    this.asked = passage
    const run = this.run
    return this.speaker.play(async () => {
      const { text, limit } = await prepare()
      if (run !== this.run) throw new Error('Read aloud cancelled.')
      this.limit = limit
      const said: Said = { ...passage, text, queued: text.length }
      this.said = [said]
      const [first, ...rest] = pieces(text, this.limit, start?.(text) ?? 0)
      if (!first) throw new Error('There is nothing to read in this message.')
      this.add(rest.map((piece) => this.clip(said, piece)))
      return this.clip(said, first)()
    })
  }

  /** Read these behind all that waits. */
  private add(clips: ReadonlyArray<() => Promise<Playable>>): void {
    // One by one: a long text in short clips is more than a call takes as its arguments.
    for (const clip of clips) this.waiting.push(clip)
    if (!this.given) this.give()
  }

  /** The speaker gets one at a time, the next as this one is made: so a long answer has no end there. */
  private give(): void {
    const clip = this.waiting.shift()
    this.given = clip !== undefined
    if (!clip) return
    this.speaker.enqueue(() => {
      this.give()
      return clip()
    })
  }

  private silence(): void {
    this.waiting = []
    this.given = false
    this.speaker.stop()
  }

  /** What is said of a message that is still written, all of it so far, and the longest clip the voice takes. */
  grow(passage: Passage, text: string, limit: number): void {
    this.limit = limit
    this.growing = passage.id
    const known = this.said.find((said) => said.id === passage.id)
    if (known) {
      known.text = text
      known.blocks = passage.blocks
    } else this.said.push({ ...passage, text, queued: 0 })
  }

  /** Read the next chunk of the message that grew last. */
  next(chunk: string): void {
    const said = this.said.find((one) => one.id === this.growing)
    const start = said ? said.text.indexOf(chunk, said.queued) : -1
    if (!said || start === -1) {
      this.add([() => this.voice.speak(chunk, said?.asked ?? false)])
      return
    }
    said.queued = start + chunk.length
    const from = Math.max(start, said.skipTo ?? 0)
    const text = chunk.slice(from - start)
    if (text) this.add([this.clip(said, { start: from, text })])
  }

  private clip(said: Said, piece: { start: number; text: string }): () => Promise<Playable> {
    const clip: Clip = { message: said.id, ...piece }
    return async () => ({ ...(await this.voice.speak(piece.text, said.asked)), clip })
  }

  /** The message `id`, while it is read. */
  reading(id: string): { passage: Passage; text: string } | null {
    const said = this.said.find((one) => one.id === id)
    return said && this.heard ? { passage: said, text: said.text } : null
  }

  /** The message `id` is drawn by other elements now, and can be brought back like this. */
  drawnBy(id: string, elements: Passage['elements'], reveal?: Passage['reveal']): void {
    const now = elements()
    let moved = false
    for (const said of this.said) {
      if (said.id !== id) continue
      const { drawn } = said
      moved ||= said === this.heard?.passage && (drawn?.length !== now.length || now.some((element, index) => element !== drawn[index]))
      Object.assign(said, { elements, drawn: now, reveal: reveal ?? said.reveal })
    }
    // While it is paused no word comes that would take the light along.
    if (moved) for (const listener of this.listeners) listener()
  }

  /** What the reading began with, from the moment it was asked for until it is stopped. */
  now(): Passage | null {
    return this.said[0] ?? this.asked
  }

  /** Every message that is read now, or was in this reading. */
  passages(): readonly Passage[] {
    return this.heard ? this.said : []
  }

  private secondsOf(id: string, at: number): number | null {
    const now = this.speaker.playing()
    const clip = now?.response.clip
    if (!now || clip?.message !== id || at < clip.start || at >= clip.start + clip.text.length) return null
    const known = this.wordsOf(now)
    // The time of that word itself: the voice may have left it out, and the next one skips it.
    const word = known?.exact ? known.list.find((one) => one.end > at - clip.start) : undefined
    return word && word.start <= at - clip.start ? word.startSeconds : null
  }

  /** Read on from the word at `at` of what is said of message `id`, once its sentence is written. */
  goTo(id: string, at: number): void {
    const from = this.said.findIndex((said) => said.id === id)
    if (from === -1) return
    const seconds = this.secondsOf(id, at)
    if (seconds !== null) {
      this.speaker.seek(seconds)
      this.speaker.resume()
      return
    }
    const rest = this.said.slice(from).flatMap((said, index) =>
      pieces(said.text.slice(0, said.queued), this.limit, index ? 0 : at).map((piece) => this.clip(said, piece)))
    const said = this.said[from]
    const isAhead = at >= said.queued
    if (!rest.length && !isAhead) return
    for (const one of this.said.slice(from)) one.skipTo = undefined
    if (isAhead) said.skipTo = at
    this.going = true
    this.silence()
    this.add(rest)
    this.going = false
    // The word lights up at once, though its sound is still made.
    this.hear({ passage: said, text: said.text, word: wordAt(said.text, at) })
  }

  private wordsOf({ response, duration }: Playing) {
    if (this.words?.of === response) return this.words
    const text = response.clip?.text
    if (!text) return null
    const given = givenWords(text, response.words)
    const length = response.duration_secs || duration
    if (!given && !Number.isFinite(length)) return null
    this.words = { of: response, list: given ?? estimateWords(text, length), exact: given !== null }
    return this.words
  }

  /** Say which word is heard, and wake again when the next one begins. */
  private follow = () => {
    clearTimeout(this.timer)
    this.timer = undefined
    // The next clip is on its way: the last word stays lit.
    const { phase } = this.speaker.getState()
    const now = this.speaker.playing()
    if (this.going || (this.heard && !now && (phase === 'loading' || phase === 'paused'))) return
    const clip = now?.response.clip
    const words = now && clip ? this.wordsOf(now) : null
    if (!now || !clip || !words) {
      this.hear(null)
      return
    }
    const index = wordIndexAt(words.list, now.seconds)
    const word = words.list[Math.max(index, 0)]
    const said = this.said.find((one) => one.id === clip.message)
    this.hear(said && word
      ? { passage: said, text: said.text, word: { start: clip.start + word.start, end: clip.start + word.end } }
      : null)
    const next = words.list[Math.max(index, 0) + 1]
    if (!now.moving || !next) return
    const wait = (next.startSeconds - WORD_START_TOLERANCE_SECONDS - now.seconds) / Math.max(now.rate, 0.1)
    this.timer = setTimeout(this.follow, Math.max(wait * 1000, 30))
  }

  private hear(next: Heard | null) {
    const last = this.heard
    if (!next && !last) return
    if (next && last && next.passage === last.passage && next.text === last.text
      && next.word.start === last.word.start && next.word.end === last.word.end) return
    this.heard = next
    for (const listener of this.listeners) listener()
  }

  stop = () => {
    this.run += 1
    this.said = []
    this.asked = null
    this.words = null
    this.silence()
  }
}
