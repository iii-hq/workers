/**
 * What this page reads aloud: one reading at a time, whoever asked for it. It
 * outlives the buttons that start it, since a reply leaves the page when it is
 * scrolled away and goes on being heard.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { speak } from '../lib/client'
import { BrowserPlayback } from '../lib/playback'
import type { PreparedSpeech } from '../lib/streaming-speech'
import { Lights } from './light'
import { Reader } from './reader'

export class Reading {
  readonly playback = new BrowserPlayback()
  readonly reader: Reader
  private readonly lights: Lights
  private readonly detach: () => void

  constructor(iii: ExtensionIii) {
    this.reader = new Reader(this.playback, {
      prepare: (text, complete) => iii.call<PreparedSpeech>('voice::speech::prepare', { text, complete }),
      speak: (text) => speak(iii, { text, text_format: 'plain', words: true }),
    })
    this.detach = this.reader.attach()
    this.lights = new Lights(this.reader)
  }

  /** How many rows show each chat: it can be open in two panes. */
  private readonly rows = new Map<string, number>()

  /** A row shows this chat. Its reading stops with the last one: the answer is called when the row goes. */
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

  /** What is read of this chat stops, and nothing else. */
  leave(session: string): void {
    if (this.reader.now()?.session === session) this.reader.stop()
  }

  dispose(): void {
    this.reader.stop()
    this.lights.dispose()
    this.detach()
  }
}
