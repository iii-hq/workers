/**
 * A picked file in a browser's database. Safari's private windows refuse a `File` there, and
 * take its bytes: then those are kept, and it is a file again when it is read.
 */

import type { Attachment } from '@/types/chat'

interface Bytes {
  /** Its own, which its chip may not have. */
  name?: string
  bytes: ArrayBuffer
  lastModified: number
}
type Stored = Omit<Attachment, 'file'> & { file?: File | Bytes }

/** Runs `put` with the files as they are, and once more with their bytes when it refuses. */
export async function putWithFiles<T extends { attachments: Attachment[] }>(
  value: T,
  put: (value: T) => Promise<void>,
): Promise<void> {
  try {
    await put(value)
  } catch (error) {
    if (!value.attachments.some((attachment) => attachment.file)) throw error
    const attachments: Stored[] = await Promise.all(
      value.attachments.map(async ({ file, ...rest }) =>
        file
          ? {
              ...rest,
              file: {
                name: file.name,
                bytes: await file.arrayBuffer(),
                lastModified: file.lastModified,
              },
            }
          : rest,
      ),
    )
    await put({ ...value, attachments } as T)
  }
}

/** The files that {@link putWithFiles} kept as bytes, as files. */
export function readWithFiles<T extends { attachments: Attachment[] }>(
  value: T,
): T {
  const attachments = (value.attachments as Stored[]).map((stored) => {
    const { file, name, type } = stored
    if (!file || !('bytes' in file) || file instanceof Blob) return stored
    const { bytes, lastModified } = file
    const own = file.name ?? name
    return { ...stored, file: new File([bytes], own, { type, lastModified }) }
  })
  return { ...value, attachments } as T
}
