/**
 * The sound of a dictation, kept on this page until its text is there. What
 * could not be written the first time is sent again from here, so nobody has to
 * say it twice. After T3 Code (`apps/web/src/speech/voiceInputSession.ts`), which
 * keeps a recording whose transcription failed.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { dictationPush, dictationStart, dictationStop } from './client'
import type { DictationStopResponse } from './types'

/** Half an hour at 32 KB a second. A longer dictation can't be sent again. */
const MOST_CHUNKS = 18_000
/** As for a microphone: no more than this on their way at a time. */
const AT_A_TIME = 4

export class KeptSound {
  private chunks: string[] = []
  private whole = true

  add(pcm16Base64: string): void {
    if (!this.whole) return
    this.chunks.push(pcm16Base64)
    if (this.chunks.length <= MOST_CHUNKS) return
    this.whole = false
    this.chunks = []
  }

  get canBeSent(): boolean {
    return this.whole && this.chunks.length > 0
  }

  /** Write all of it in a dictation of its own. A chunk that gets lost fails it; once it is `unwanted` no more is sent. */
  async write(iii: ExtensionIii, outputFunctionId: string, unwanted: () => boolean): Promise<DictationStopResponse> {
    const { session_id } = await dictationStart(iii, { output_function_id: outputFunctionId })
    try {
      for (let from = 0; from < this.chunks.length; from += AT_A_TIME) {
        if (unwanted()) {
          void dictationStop(iii, { session_id, discard: true }).catch(() => undefined)
          return { session_id, text: '', segments: [], duration_secs: 0 }
        }
        await Promise.all(this.chunks.slice(from, from + AT_A_TIME)
          .map((pcm16_base64, index) => dictationPush(iii, { session_id, seq: from + index, pcm16_base64 })))
      }
      return await dictationStop(iii, { session_id })
    } catch (error) {
      void dictationStop(iii, { session_id, discard: true }).catch(() => undefined)
      throw error
    }
  }
}
