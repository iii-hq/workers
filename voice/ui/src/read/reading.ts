/**
 * What this page reads aloud: one reading at a time, whoever asked for it. It
 * outlives the buttons that start it, since a reply leaves the page when it is
 * scrolled away and goes on being heard.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { speak } from '../lib/client'
import { showOnLockScreen } from '../lib/lock-screen'
import { BrowserPlayback } from '../lib/playback'
import { readingSettings, subscribeReading } from '../lib/reading-settings'
import type { PreparedSpeech } from '../lib/streaming-speech'
import { Lights } from './light'
import { Reader } from './reader'

export class Reading {
  readonly playback = new BrowserPlayback()
  readonly reader: Reader
  readonly lights: Lights
  private readonly detach: () => void

  constructor(iii: ExtensionIii) {
    this.reader = new Reader(this.playback, {
      prepare: (text, complete) => iii.call<PreparedSpeech>('voice::speech::prepare', { text, complete }),
      speak: (text) => speak(iii, { text, text_format: 'plain', words: true }),
    })
    const follow = this.reader.attach()
    this.lights = new Lights(this.reader)
    const sound = () => {
      const { speed, volume } = readingSettings()
      this.playback.setSound(speed, volume)
    }
    sound()
    const settings = subscribeReading(sound)
    const leaveLockScreen = showOnLockScreen(this.playback, () => this.stop())
    this.detach = () => {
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

  /** How often somebody pressed Stop: a voice chat that began before the last one is over. */
  stops = 0

  /** Somebody pressed Stop. */
  stop = (): void => {
    this.stops += 1
    this.reader.stop()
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
