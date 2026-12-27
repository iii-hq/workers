/**
 * Say at once when a photo will not reach the agent.
 *
 * An iPhone photo is HEIC. No model reads it, and only Safari can convert it.
 * Without this the person learns it after sending, from a notice under a
 * message the agent already answered without the photo.
 */

import type { Attachment } from '@/types/chat'
import {
  opensInBrowser,
  type PictureCheck,
  sniffImageMime,
} from './image-bytes'

const PHOTO_MIME = new Set(['image/heic', 'image/heif'])

/** A sentence about the photos this browser cannot convert, or `null`. */
export async function photoNotice(
  attachments: Attachment[],
  opens: PictureCheck = opensInBrowser,
): Promise<string | null> {
  const names: string[] = []
  for (const { file, name } of attachments) {
    if (!file) continue
    const start = await file
      .slice(0, 16)
      .arrayBuffer()
      .catch(() => null)
    const mime = start && sniffImageMime(new Uint8Array(start))
    if (mime && PHOTO_MIME.has(mime) && !(await opens(file))) names.push(name)
  }
  if (names.length === 0) return null
  return names.length === 1
    ? `The agent won't see ${names[0]}: it is a HEIC photo, which this browser can't convert. Save it as a JPEG and attach that.`
    : `The agent won't see ${names.join(', ')}: they are HEIC photos, which this browser can't convert. Save them as JPEGs and attach those.`
}
