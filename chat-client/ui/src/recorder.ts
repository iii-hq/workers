/** What a person says for a message: from the microphone to the worker, one recording for each place in the chat. */

import { useCallback, useSyncExternalStore } from 'react'
import type { ChatEvent, Recording, Spoken } from './api'
import { type OpenMicrophone, openMicrophone, whyNoMicrophone } from './microphone'
import type { ChatModel } from './model'
import { later } from './outbox'
import { BARS, loud, pcm16, RATE } from './pcm'
import { say } from './say'
import { toBase64 } from './transfer'

export type As = 'voice' | 'words'

export interface Take {
  /** `kept`: it is over, and waits for what the person wants of it. `ends`: they said it. */
  stage: 'opens' | 'records' | 'kept' | 'ends'
  as: As
  seconds: number
  /** How loud it was, 0 to 1, the newest last. */
  bars: readonly number[]
  /** All that was heard until now. */
  words: string
  /** Why nobody writes down what is said. Empty while somebody does. */
  deaf: string
  /** Why it stopped by itself, or what is odd about it. */
  note: string
}

/** What the field of a place shows of it. */
export interface Talk {
  take: Take | null
  /** It was thrown away a moment ago, and can still come back. */
  thrown: boolean
  /** What went wrong. The recording, if there is one, is still there. */
  wrong: string | null
}

const SILENT: Talk = { take: null, thrown: false, wrong: null }

/** The worker takes no more. */
export const MOST_SECONDS = 5 * 60
/** What goes in one call: a quarter of a second, or what came together while the worker was away. */
const PIECE = RATE / 4
const MOST_AT_ONCE = RATE * 8
/** So long a recording that was thrown away can come back. */
export const COMES_BACK = 8_000
/** The worker forgets a recording that nobody touches for five minutes: before that it becomes a file. */
const BECOMES_A_FILE = 4 * 60_000
/** After so many seconds without any sound at all something is not right. */
const TOO_SILENT = 3
const TRIES = 40

interface One {
  key: string
  conversation: string
  take: Take
  /** Asked for as soon as the microphone is; what is said before the answer waits. */
  id: string | null
  microphone: Promise<{ stop(): Promise<void> }>
  begun: Promise<void>
  waits: Float32Array[]
  /** The piece that is on its way. The same one goes again until it is taken. */
  piece: string | null
  seq: number
  goes: Promise<void> | null
  samples: number
  bar: Float32Array[]
  heard: number
  hushed: Promise<void> | null
  /** Nothing more is taken from the microphone, or for it. */
  shut: boolean
  gone: boolean
  /** Once it is a file: its words are what was heard. */
  spoken: Promise<Spoken> | null
  timer?: ReturnType<typeof setTimeout>
}

const join = (pieces: readonly Float32Array[]): Float32Array => {
  const all = new Float32Array(pieces.reduce((sum, p) => sum + p.length, 0))
  let at = 0
  for (const piece of pieces) {
    all.set(piece, at)
    at += piece.length
  }
  return all
}
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms))

export class Recorder {
  #talks = new Map<string, Talk>()
  #ones = new Map<string, One>()
  #listeners = new Set<() => void>()

  constructor(
    private readonly model: Pick<ChatModel, 'call'>,
    private readonly open: OpenMicrophone = openMicrophone,
  ) {}

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener)
    return () => void this.#listeners.delete(listener)
  }
  of = (key: string): Talk => this.#talks.get(key) ?? SILENT

  #tell(key: string, change: Partial<Talk>): void {
    const next = { ...this.of(key), ...change }
    if (next.take || next.thrown || next.wrong) this.#talks.set(key, next)
    else this.#talks.delete(key)
    for (const listener of this.#listeners) listener()
  }
  #show(one: One, change: Partial<Take>): void {
    one.take = { ...one.take, ...change }
    if (this.#ones.get(one.key) === one && !this.of(one.key).thrown) this.#tell(one.key, { take: one.take })
  }

  /** Called by the press itself: a phone opens its microphone for nothing else. */
  start(key: string, conversation: string): void {
    // There is one microphone. What was said elsewhere is kept there.
    for (const other of this.#ones.values()) if (other.key !== key) this.leave(other.key)
    this.#drop(this.#ones.get(key))
    const one: One = {
      key,
      conversation,
      take: { stage: 'opens', as: 'voice', seconds: 0, bars: [], words: '', deaf: '', note: '' },
      id: null,
      microphone: Promise.resolve({ stop: async () => {} }),
      begun: Promise.resolve(),
      waits: [],
      piece: null,
      seq: 0,
      goes: null,
      samples: 0,
      bar: [],
      heard: -1,
      hushed: null,
      shut: false,
      gone: false,
      spoken: null,
    }
    this.#ones.set(key, one)
    globalThis.addEventListener?.('pagehide', this.close)
    this.#tell(key, { take: one.take, thrown: false, wrong: null })
    one.microphone = this.open(
      (sound) => this.#take(one, sound),
      () => this.#keep(one, 'The microphone is gone. What was said until then is here.'),
    )
    one.microphone.then(
      () => one.take.stage === 'opens' && this.#show(one, { stage: 'records' }),
      (error) => this.#fail(one, whyNoMicrophone(error)),
    )
    // Nothing is asked of the worker, nor of whoever writes the words down, before the person let the page hear them.
    one.begun = one.microphone.then(async () => {
      if (one.gone) return
      const begun = await this.model.call<Recording>('voice::begin', { conversation, words: true })
      if (one.gone) return void this.model.call('voice::end', { id: begun.id, as: 'drop' }).catch(() => {})
      one.id = begun.id
      this.#show(one, begun.words ? { deaf: '' } : { deaf: begun.why, as: 'voice' })
      void this.#go(one)
    })
    one.begun.catch((error) => this.#fail(one, say(error)))
  }

  as(key: string, as: As): void {
    const one = this.#ones.get(key)
    if (one && one.take.stage !== 'ends') this.#show(one, { as })
  }

  #take(one: One, sound: Float32Array): void {
    if (one.shut || sound.length === 0) return
    const room = MOST_SECONDS * RATE - one.samples
    const taken = sound.length > room ? sound.subarray(0, room) : sound
    one.samples += taken.length
    one.waits.push(taken)
    one.bar.push(taken)
    const bars = [...one.take.bars]
    const width = Math.floor(RATE / BARS)
    let rest = join(one.bar)
    while (rest.length >= width) {
      bars.push(loud(rest.subarray(0, width)))
      rest = rest.slice(width)
    }
    one.bar = [rest]
    if (bars.length > one.take.bars.length) {
      const seconds = one.samples / RATE
      const silent = seconds >= TOO_SILENT && bars.every((bar) => bar === 0)
      const note = silent ? 'Nothing is heard. Is it the right microphone, and is it on?' : ''
      this.#show(one, { bars, seconds, note })
    }
    if (one.samples >= MOST_SECONDS * RATE) this.#keep(one, 'A voice message has at most 5 minutes.')
    else if (one.waits.reduce((sum, w) => sum + w.length, 0) >= PIECE) void this.#go(one)
  }

  /** Brings what waits to the worker, one piece after the other: it takes them in their order. */
  #go(one: One): Promise<void> {
    one.goes ??= this.#send(one).finally(() => {
      one.goes = null
    })
    return one.goes
  }
  async #send(one: One): Promise<void> {
    for (let tries = 0; one.id && !one.gone; ) {
      if (!one.piece) {
        if (one.waits.length === 0) return
        const all = join(one.waits)
        // A little of it waits for more, until there is no more.
        if (all.length < PIECE && !one.shut) return
        one.piece = toBase64(pcm16(all.subarray(0, MOST_AT_ONCE)))
        one.waits = all.length > MOST_AT_ONCE ? [all.slice(MOST_AT_ONCE)] : []
      }
      try {
        await this.model.call('voice::audio', { id: one.id, seq: one.seq, pcm16: one.piece })
        one.seq++
        one.piece = null
        tries = 0
      } catch (error) {
        if (one.gone) return
        if (!later(error) || ++tries > TRIES) {
          one.piece = null
          one.waits = []
          this.#keep(one, say(error))
          return
        }
        await wait(Math.min(250 * 2 ** tries, 4_000))
      }
    }
  }

  /** What the worker heard. The engine may bring it in another order. */
  hear(event: Extract<ChatEvent, { type: 'voice' }>): void {
    for (const one of this.#ones.values()) {
      if (one.id !== event.id || event.seq <= one.heard) continue
      one.heard = event.seq
      if (event.words !== one.take.words) this.#show(one, { words: event.words })
    }
  }

  /** Lets the microphone go. All that was said is with the worker after that. */
  #hush(one: One): Promise<void> {
    one.hushed ??= this.#letGo(one)
    return one.hushed
  }
  async #letGo(one: One): Promise<void> {
    const microphone = await one.microphone
    await microphone.stop()
    one.shut = true
    await one.begun
    // What is on its way may have left before the last of it was there.
    while (one.goes) await one.goes
    await this.#go(one)
  }

  /** It is over by itself. The person says what becomes of it. */
  #keep(one: One, note: string): void {
    if (one.gone || (one.take.stage !== 'opens' && one.take.stage !== 'records')) return
    this.#show(one, { stage: 'kept', note })
    void this.#hush(one).catch(() => {})
    clearTimeout(one.timer)
    one.timer = setTimeout(() => void this.#file(one).catch(() => {}), BECOMES_A_FILE)
  }

  /** As a file it stays with the worker for as long as it takes. */
  #file(one: One): Promise<Spoken> {
    clearTimeout(one.timer)
    one.spoken ??= this.#hush(one)
      .then(() => this.#end<{ voice: Spoken }>(one, 'voice'))
      .then(({ voice }) => voice)
    one.spoken.catch(() => {
      one.spoken = null
    })
    return one.spoken
  }

  async #end<T>(one: One, as: As): Promise<T> {
    for (let tries = 0; ; tries++) {
      if (!one.id) throw new Error('Nothing was recorded.')
      try {
        return await this.model.call<T>('voice::end', { id: one.id, as })
      } catch (error) {
        // Whoever did not get the answer asks again, and gets the same.
        if (!later(error) || tries >= 4) throw error
        await wait(500 * 2 ** tries)
      }
    }
  }

  /** What the person wanted of it. Null when it did not come to that: then it is said, and the recording stays. */
  async use(key: string): Promise<{ voice: Spoken } | { text: string } | null> {
    const one = this.#ones.get(key)
    if (!one || one.take.stage === 'opens' || one.take.stage === 'ends') return null
    const { as } = one.take
    clearTimeout(one.timer)
    this.#show(one, { stage: 'ends', note: '' })
    this.#tell(key, { wrong: null })
    try {
      let used: { voice: Spoken } | { text: string }
      if (as === 'voice') used = { voice: await this.#file(one) }
      else if (one.spoken) used = { text: (await one.spoken).words }
      else {
        await this.#hush(one)
        used = await this.#end<{ text: string }>(one, 'words')
      }
      if ('text' in used && !used.text) {
        throw new Error('No words were heard. Send it as a voice message, or say it again.')
      }
      if (one.gone) return null
      this.#forget(one)
      this.#tell(key, SILENT)
      return used
    } catch (error) {
      if (one.gone) return null
      this.#show(one, { stage: 'kept' })
      this.#tell(key, { wrong: say(error) })
      return null
    }
  }

  /** It comes back for a moment, unless there is hardly anything in it. */
  throwAway(key: string): void {
    const one = this.#ones.get(key)
    if (!one || one.take.stage === 'ends') return
    if (one.take.seconds < 1) {
      this.#drop(one)
      this.#tell(key, SILENT)
      return
    }
    if (one.take.stage === 'records') this.#keep(one, '')
    clearTimeout(one.timer)
    one.timer = setTimeout(() => {
      this.#drop(one)
      this.#tell(key, { thrown: false })
    }, COMES_BACK)
    this.#tell(key, { take: null, thrown: true, wrong: null })
  }
  bringBack(key: string): void {
    const one = this.#ones.get(key)
    if (!one || !this.of(key).thrown) return
    clearTimeout(one.timer)
    one.timer = setTimeout(() => void this.#file(one).catch(() => {}), BECOMES_A_FILE)
    this.#tell(key, { take: one.take, thrown: false })
  }

  /** The person went somewhere else in the chat: nothing is heard there, and what was said waits here. */
  leave(key: string): void {
    const one = this.#ones.get(key)
    if (!one) {
      if (this.of(key).wrong) this.#tell(key, SILENT)
      return
    }
    if (one.take.stage === 'opens' || (one.take.stage === 'records' && one.take.seconds < 1)) {
      this.#drop(one)
      this.#tell(key, SILENT)
    } else if (one.take.stage === 'records') {
      this.#keep(one, 'It stopped when you left. Send it, or throw it away.')
      void this.#file(one).catch(() => {})
    }
  }

  /** The page is closed. Told of it, the worker keeps nothing for it: it takes only a few recordings at once. */
  close = (): void => {
    for (const one of this.#ones.values()) {
      this.#drop(one)
      this.#tell(one.key, SILENT)
    }
  }

  #fail(one: One, why: string): void {
    if (one.gone) return
    this.#drop(one)
    this.#tell(one.key, { take: null, thrown: false, wrong: why })
  }
  #forget(one: One): void {
    one.gone = true
    one.shut = true
    clearTimeout(one.timer)
    if (this.#ones.get(one.key) === one) this.#ones.delete(one.key)
    if (this.#ones.size === 0) globalThis.removeEventListener?.('pagehide', this.close)
  }
  #drop(one: One | undefined): void {
    if (!one) return
    this.#forget(one)
    void one.microphone.then((microphone) => microphone.stop()).catch(() => {})
    if (one.id) void this.model.call('voice::end', { id: one.id, as: 'drop' }).catch(() => {})
  }
}

export function useTalk(recorder: Recorder, key: string): Talk {
  return useSyncExternalStore(
    recorder.subscribe,
    useCallback(() => recorder.of(key), [recorder, key]),
  )
}
