/**
 * Recordings in a message.
 *
 * The chat's model is sent no sound, so a voice memo reached the agent as a file
 * it can't read. At send time the `voice` worker writes down what is said in it,
 * with whoever the person chose to listen, and the words go in as the same
 * `<attached-file …>` block a document gets. The recording itself stays with
 * the message, and its chip plays it.
 */

import type { Attachment } from '@/types/chat'
import {
  ATTACHED_FILE_PREFIX,
  type AttachmentFailure,
  type AttachmentReadSummary,
  bytesToBase64,
  type CallFn,
  callOr,
  describeWorkerFailure,
  escapeAttr,
  extensionOf,
  isWorkerMissing,
  reportDropped,
} from './shared'
import { toWav } from './wav'

export const TRANSCRIBE_FUNCTION_ID = 'voice::transcribe'

/**
 * The most `voice::transcribe` takes inline (its `max_audio_bytes`): a little
 * over five minutes of what `toWav` makes.
 */
export const MAX_WAV_BYTES = 10 * 1024 * 1024

/** For a file that comes without a type, as from an archive. */
const AUDIO_EXTENSIONS = new Set([
  'm4a',
  'mp3',
  'wav',
  'ogg',
  'oga',
  'opus',
  'flac',
  'aac',
  'amr',
])

export interface ExpandedRecordings {
  blocks: string[]
  read: AttachmentReadSummary[]
  failures: AttachmentFailure[]
}

/**
 * The type a recording is kept under. One that came without gets it from its
 * name, which the chip replaces once the recording is written down.
 */
export function audioType(file: Pick<File, 'name' | 'type'>): string {
  if (file.type.startsWith('audio/') || !isAudioAttachment(file)) {
    return file.type
  }
  const extension = extensionOf(file.name)
  const known: Record<string, string> = {
    m4a: 'audio/mp4',
    mp3: 'audio/mpeg',
    oga: 'audio/ogg',
    opus: 'audio/ogg',
  }
  return known[extension] ?? `audio/${extension}`
}

/** Whether an attachment is a recording. */
export function isAudioAttachment(
  attachment: Pick<Attachment, 'name' | 'type'>,
): boolean {
  if (attachment.type.startsWith('audio/')) return true
  // Some browsers and systems have one type for all of Ogg.
  const saysLittle = [
    '',
    'application/octet-stream',
    'application/ogg',
    'video/ogg',
  ]
  return (
    saysLittle.includes(attachment.type) &&
    AUDIO_EXTENSIONS.has(extensionOf(attachment.name))
  )
}

interface TranscriptWire {
  text?: string
  duration_secs?: number
  model?: string
}

/** Write down every attached recording, one after the other: they share a recogniser. */
export async function expandAudioAttachments(
  attachments: Attachment[],
  invoke?: CallFn,
  read_: typeof toWav = toWav,
): Promise<ExpandedRecordings> {
  const recordings = attachments.filter((a) => isAudioAttachment(a) && a.file)
  const blocks: string[] = []
  const read: AttachmentReadSummary[] = []
  const failures: AttachmentFailure[] = []
  const call = callOr(invoke)

  for (const [i, attachment] of recordings.entries()) {
    let wav: Uint8Array
    try {
      wav = await read_(attachment.file as File, MAX_WAV_BYTES)
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err)
      reportDropped([attachment], reason, { blocks, failures })
      continue
    }
    try {
      const said = (await call(TRANSCRIBE_FUNCTION_ID, {
        audio_base64: bytesToBase64(wav),
      })) as TranscriptWire
      const text = (said.text ?? '').trim()
      const length = clock(said.duration_secs ?? 0)
      const attrs = [
        `path="${escapeAttr(attachment.name)}"`,
        `size="${attachment.size}"`,
        'format="transcript"',
        `length="${length}"`,
        ...(said.model ? [`written-by="${escapeAttr(said.model)}"`] : []),
      ]
      const note = text
        ? 'What is said in this recording, written down by a speech model. Words may be misheard; the sound itself is not in this message.'
        : 'No words were heard in this recording. The sound itself is not in this message.'
      blocks.push(
        `${ATTACHED_FILE_PREFIX}${attrs.join(' ')}>\n${note}${text ? `\n\n${text}` : ''}\n</attached-file>`,
      )
      const chars = text.length.toLocaleString('en-US')
      read.push({
        id: attachment.id,
        label: `${attachment.name} · ${length} · ${text ? `${chars} chars` : 'no words'}`,
      })
    } catch (err) {
      // Without the worker, or with one that doesn't answer, the next one would
      // fail the same way, and a call waits five minutes for its answer.
      const down =
        isWorkerMissing(err) || (err as { code?: unknown })?.code === 'TIMEOUT'
      reportDropped(
        down ? recordings.slice(i) : [attachment],
        describeWorkerFailure(told(err), 'voice'),
        { blocks, failures },
      )
      if (down) break
    }
  }

  return { blocks, read, failures }
}

/** `63.4` as `1:03`. */
function clock(seconds: number): string {
  const whole = Math.round(seconds)
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`
}

/**
 * The sentence in a refusal of `voice`. When there is something a person can do,
 * such as downloading a model, its message is JSON with that sentence in it.
 */
function told(err: unknown): unknown {
  const message = (err as { message?: unknown } | null)?.message
  if (typeof message !== 'string') return err
  const from = message.indexOf('{')
  if (from < 0) return err
  try {
    const problem = JSON.parse(message.slice(from)) as { message?: unknown }
    return typeof problem.message === 'string'
      ? new Error(problem.message)
      : err
  } catch {
    return err
  }
}
