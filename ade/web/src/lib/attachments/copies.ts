import type { Attachment } from '@/types/chat'

/** The copy of the same file that is among `attachments`; none for a file
    without a source, whatever its name. */
export function copyOf(
  source: string | undefined,
  attachments: readonly Attachment[],
): Attachment | undefined {
  return source === undefined
    ? undefined
    : attachments.find((attachment) => attachment.source === source)
}

/** A chip that leaves the draft: what was stored of it is deleted then, so one
    that comes back by undo is uploaded again. */
export function withoutStored(chip: Attachment): Attachment {
  if (!chip.file) return chip
  const { attachmentId: _, ...own } = chip
  return own
}

export async function sameBytes(
  a: File | undefined,
  b: File | undefined,
): Promise<boolean> {
  if (!a || !b || a.size !== b.size) return false
  const [left, right] = (
    await Promise.all([a.arrayBuffer(), b.arrayBuffer()])
  ).map((buffer) => new Uint8Array(buffer))
  return left.every((byte, i) => byte === right[i])
}
