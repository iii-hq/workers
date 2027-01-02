/**
 * What this page reads aloud: one reading at a time, whoever asked for it. It
 * outlives the buttons that start it, since a reply leaves the page when it is
 * scrolled away and goes on being heard.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { speak } from '../lib/client'
import { showOnLockScreen } from '../lib/lock-screen'
import { BrowserPlayback } from '../lib/playback'
import { choicesList, readsNow } from '../lib/choices'
import { readBy, readingSettings, type ReadParts, readParts, type Reads, subscribeReading } from '../lib/reading-settings'
import type { PreparedSpeech } from '../lib/streaming-speech'
import { Lights } from './light'
import { Reader } from './reader'

/** The two switches that anything is read by. */
export interface Parts { read_aloud: boolean; voice_chat: boolean }

export class Reading {
  readonly playback = new BrowserPlayback()
  readonly reader: Reader
  readonly lights: Lights
  private readonly detach: () => void

  /** Who reads aloud on the engine, asked once for each reading. */
  private reads: Promise<Reads | null> | null = null

  constructor(private readonly iii: ExtensionIii) {
    this.reader = new Reader(this.playback, {
      prepare: (text, complete) => this.prepare(text, complete),
      speak: async (text, asked) => speak(iii, { text, text_format: 'plain', words: true, ...(asked ? {} : { voice_chat: true }), ...readBy(readingSettings(), await this.whoReads()) }),
    })
    const follow = this.reader.attach()
    this.lights = new Lights(this.reader)
    const sound = () => {
      const { speed, volume } = readingSettings()
      this.playback.setSound(speed ?? 1, volume)
    }
    sound()
    const settings = subscribeReading(sound)
    // The configuration says nothing when it names another service.
    const over = this.playback.subscribe(() => {
      const { phase } = this.playback.getState()
      if (phase === 'idle' || phase === 'error') this.forgetWhoReads()
    })
    const leaveLockScreen = showOnLockScreen(this.playback, () => this.stop())
    this.detach = () => {
      over()
      follow()
      settings()
      leaveLockScreen()
    }
  }

  /** How many rows show each chat: it can be open in two panes. */
  private readonly rows = new Map<string, number>()

  /** A row shows this chat. Its voice chat ends with the last one: the answer is called when the row goes. */
  enter(session: string): () => void {
    this.rows.set(session, (this.rows.get(session) ?? 0) + 1)
    return () => {
      const left = (this.rows.get(session) ?? 1) - 1
      if (left) this.rows.set(session, left)
      else {
        this.rows.delete(session)
        this.leave(session)
      }
    }
  }

  /** The text as it is said, without what this person leaves out. */
  prepare = (text: string, complete: boolean, parts: ReadParts = readParts(readingSettings())): Promise<PreparedSpeech> =>
    this.iii.call<PreparedSpeech>('voice::speech::prepare', { text, complete, ...parts })

  /** Only a person who chose a voice needs to know whose it is. */
  private whoReads(): Promise<Reads | null> {
    if (!readingSettings().voice) return Promise.resolve(null)
    this.reads ??= choicesList(this.iii).then((choices) => readsNow(choices.reading), () => {
      this.forgetWhoReads()
      return null
    })
    return this.reads
  }

  /** Somebody else may read aloud now. */
  forgetWhoReads = (): void => { this.reads = null }

  private parts: Parts = { read_aloud: true, voice_chat: true }
  private readonly partsListeners = new Set<() => void>()
  /** Which of the two are switched on. */
  getParts = (): Parts => this.parts
  subscribeParts = (listener: () => void) => {
    this.partsListeners.add(listener)
    return () => { this.partsListeners.delete(listener) }
  }

  /** What is read by the yes of a part that is off stops; what the other one reads goes on. */
  setParts({ read_aloud, voice_chat }: Parts): void {
    if (read_aloud === this.parts.read_aloud && voice_chat === this.parts.voice_chat) return
    this.parts = { read_aloud, voice_chat }
    const now = this.reader.now()
    if (now && !(now.asked ? read_aloud : voice_chat)) this.reader.stop()
    for (const listener of this.partsListeners) listener()
  }

  /** How often somebody pressed Stop while a chat was read: its voice chat that began before the last one is over. */
  private readonly stops = new Map<string, number>()
  stopsOf = (session: string): number => this.stops.get(session) ?? 0

  /** Somebody pressed Stop. */
  stop = (): void => {
    const session = this.reader.now()?.session
    if (session) this.silence(session)
    else this.reader.stop()
  }

  /** The voice chat of `session` is over, in every pane that shows it. */
  silence(session: string): void {
    this.stops.set(session, this.stopsOf(session) + 1)
    this.reader.stop()
  }

  /** What is heard or made now was asked for, or is of another chat: `session` does not begin over it. */
  taken(session: string): boolean {
    const { phase } = this.playback.getState()
    const now = this.reader.now()
    return phase !== 'idle' && phase !== 'error' && now !== null && (now.asked || now.session !== session)
  }

  /**
   * What a voice chat reads of this chat stops. What somebody asked to hear goes
   * on, with the player beside it.
   */
  leave(session: string): void {
    const now = this.reader.now()
    if (now?.session === session && !now.asked) this.reader.stop()
  }

  dispose(): void {
    this.reader.stop()
    this.lights.dispose()
    this.detach()
  }
}
