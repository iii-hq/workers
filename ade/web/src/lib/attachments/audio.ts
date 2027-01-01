/**
 * Recordings.
 *
 * The app reads nothing out of one. It is stored with the message like every
 * file, and the harness decides what the model gets: the recording itself, a
 * transcript made on the engine's machine, or the note that names the file.
 * It writes that down as a `recording` entry, and the chip on the message
 * says it.
 */

import type { Attachment, Message } from '@/types/chat'
import { extensionOf } from './shared'

/** The harness's entry for one recording (`harness/src/recordings.rs`). */
export const RECORDING_CUSTOM_TYPE = 'recording'

export type ReachedAs = 'recording' | 'transcript' | 'none'

const LABELS: Record<ReachedAs, string> = {
  recording: 'Sent as a recording',
  transcript: 'Sent as a transcript',
  none: 'Not transcribed',
}

/** The harness's reasons for a recording without a transcript. */
const REASONS: Record<string, string> = {
  no_voice: 'The Voice worker is missing or too old.',
  no_model: 'Voice has no model on this machine to write it down.',
  service: 'Voice is set to a service, and a recording stays on this machine.',
  refused:
    'Voice did not take it: the format or the length, or listening is off.',
  no_words: 'No words were heard in it.',
  too_slow: 'Writing it down took too long.',
  failed: 'Voice did not answer. Attach it again to try once more.',
}

const AUDIO_EXTENSIONS = new Set(['wav', 'mp3', 'm4a', 'ogg'])

export function isAudioAttachment(attachment: Attachment): boolean {
  return (
    attachment.type.toLowerCase().startsWith('audio/') ||
    (['', 'application/octet-stream'].includes(attachment.type) &&
      AUDIO_EXTENSIONS.has(extensionOf(attachment.name)))
  )
}

/** What the chip of a sent recording says after its name; none until known. */
export function reachedLabel(attachment: Attachment): string | undefined {
  return attachment.reachedAs && LABELS[attachment.reachedAs]
}

/** Why it was not transcribed, for the chip's tooltip. */
export function reachedReason(attachment: Attachment): string | undefined {
  const { reachedAs, reachedWhy } = attachment
  return reachedAs === 'none' &&
    reachedWhy &&
    Object.hasOwn(REASONS, reachedWhy)
    ? REASONS[reachedWhy]
    : undefined
}

function isReachedAs(value: unknown): value is ReachedAs {
  return typeof value === 'string' && Object.hasOwn(LABELS, value)
}

/** `messages` with `data`, a `recording` entry's, on the chip of its file. */
export function markRecording(messages: Message[], data: unknown): Message[] {
  const {
    attachment_id: id,
    sent_as: reachedAs,
    why,
  } = (data ?? {}) as {
    attachment_id?: unknown
    sent_as?: unknown
    why?: unknown
  }
  if (typeof id !== 'string' || !isReachedAs(reachedAs)) return messages
  const reachedWhy = typeof why === 'string' ? why : undefined
  const holds = (message: Message) =>
    message.role === 'user' &&
    message.attachments?.some((a) => a.attachmentId === id)
  if (!messages.some(holds)) return messages
  return messages.map((message) =>
    message.role === 'user' && holds(message)
      ? {
          ...message,
          attachments: message.attachments?.map((a) =>
            a.attachmentId === id ? { ...a, reachedAs, reachedWhy } : a,
          ),
        }
      : message,
  )
}

/**
 * `next`, a message read again, with what the chips of `before` already say:
 * the message's own entry does not know it.
 */
export function keepReached<T extends Message>(
  next: T,
  before: Message | undefined,
): T {
  if (next.role !== 'user' || before?.role !== 'user') return next
  const known = new Map(before.attachments?.map((a) => [a.attachmentId, a]))
  if (![...known.values()].some((a) => a.reachedAs)) return next
  return {
    ...next,
    attachments: next.attachments?.map((a) => {
      const was = known.get(a.attachmentId)
      return a.reachedAs || !was?.reachedAs
        ? a
        : { ...a, reachedAs: was.reachedAs, reachedWhy: was.reachedWhy }
    }),
  }
}
