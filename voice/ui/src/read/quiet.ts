/** The microphone would hear the voice. */

import type { DictationController } from '../lib/dictation'
import type { Reading } from './reading'

/**
 * Nothing goes on being read once a dictation begins, and an answer that is only
 * now read waits too. What somebody asks for while they dictate does not. The
 * answer ends that.
 */
export function quietForDictation(
  controller: Pick<DictationController, 'listening' | 'subscribe'>,
  { playback, reader }: Pick<Reading, 'playback' | 'reader'>,
): () => void {
  let { listening } = controller
  const offs = [
    // It also tells of each word that is heard.
    controller.subscribe(() => {
      const begins = controller.listening && !listening
      listening = controller.listening
      if (begins) playback.pause()
    }),
    playback.subscribe(() => {
      if (controller.listening && playback.getState().phase === 'loading' && !reader.now()?.asked) playback.pause()
    }),
  ]
  return () => { for (const off of offs) off() }
}
