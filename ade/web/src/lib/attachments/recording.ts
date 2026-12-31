/**
 * Which attached files are recordings, so that the chip of a sent one plays it.
 */

import type { Attachment } from '@/types/chat'
import { extensionOf } from './shared'

/** The type a recording is kept under when it comes without one, by its name. */
const TYPES: Record<string, string> = {
  m4a: 'audio/mp4',
  mp3: 'audio/mpeg',
  wav: 'audio/wav',
  ogg: 'audio/ogg',
  oga: 'audio/ogg',
  opus: 'audio/ogg',
  flac: 'audio/flac',
  aac: 'audio/aac',
  amr: 'audio/amr',
}

/** Of a file from an archive, and what some browsers say of all of Ogg. */
const SAYS_LITTLE = [
  '',
  'application/octet-stream',
  'application/ogg',
  'video/ogg',
]

/** The type a file is kept under. */
export function audioType(file: Pick<File, 'name' | 'type'>): string {
  if (!SAYS_LITTLE.includes(file.type)) return file.type
  return TYPES[extensionOf(file.name)] ?? file.type
}

/** Whether an attachment is a recording. */
export function isRecording(
  attachment: Pick<Attachment, 'name' | 'type'>,
): boolean {
  return audioType(attachment).startsWith('audio/')
}
