/**
 * What the chip, the agent and the sent message call an attachment.
 *
 * A picture is `Image #n`: the n-th picture of the message, counted by where
 * it stands in the text. Two pasted screenshots are both `image.png`, and the
 * agent gets pictures in this order, so the number is how it tells them apart.
 * Nobody stores it; the harness and the agents' workers count the same way.
 */

import type { Attachment } from '@/types/chat'
import { isImageAttachment } from './images'
import { isOffset } from './placement'

/** Whether it is sent as a picture. An SVG is sent as its text. */
export function isPicture(attachment: Attachment): boolean {
  return isImageAttachment(attachment) && attachment.type !== 'image/svg+xml'
}

/** Each picture's name by chip id; anything else goes by its file name. */
export function pictureNames(
  attachments: readonly Attachment[],
): Map<string, string> {
  const place = ({ offset }: Attachment) =>
    isOffset(offset) ? offset : Number.POSITIVE_INFINITY
  const names = new Map<string, string>()
  attachments
    .filter(isPicture)
    // Two without a place are equal, which a subtraction would make NaN.
    .sort((a, b) => (place(a) === place(b) ? 0 : place(a) - place(b)))
    .forEach(({ id }) => {
      // A second place of the same picture keeps its name.
      if (!names.has(id)) names.set(id, `Image #${names.size + 1}`)
    })
  return names
}
