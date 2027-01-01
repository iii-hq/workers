import type { ExtensionIii } from '@iii-dev/console-ui'
import { transcribe } from './client'
import { base64FromInt16, problemOf } from './format'
import { toWav } from './to-wav'
import type { TranscribeResponse } from './types'

/** The worker's code for a kind of recording it doesn't know. */
const UNREADABLE = 'unreadable_sound'

/** The text of a chosen file: it goes as it is, and as a WAV of at most
    `maxBytes` from the browser only when the worker can't read it. */
export async function transcribeFile(
  iii: ExtensionIii,
  file: { sound: File; base64: string },
  maxBytes: number,
): Promise<TranscribeResponse> {
  try {
    return await transcribe(iii, { audio_base64: file.base64 })
  } catch (err) {
    if (problemOf(err).code !== UNREADABLE) throw err
    const wav = await toWav(file.sound, maxBytes)
    return transcribe(iii, { audio_base64: base64FromInt16(new Int16Array(wav.buffer)) })
  }
}
