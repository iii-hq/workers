/**
 * A file of the machine iii runs on, for the computer the browser runs on.
 * They can be two machines, so the bytes come over the engine, one bounded
 * piece after the other, and are a download or a picture once all are here.
 */
import { errorMessage } from '@iii-dev/console-ui/format'
import { getIiiClient, type IiiClient } from './iii-client'
import { saveBlob } from './save-blob'
import { WORKSPACE_ROOTS_FUNCTION_ID } from './working-dir'

/** The page holds the whole file until the browser has it. */
export const DOWNLOAD_MAX_BYTES = 512 * 1024 * 1024
const PIECE_BYTES = 1024 * 1024

export interface DownloadOptions {
  /** Not called for a file that came in one piece. */
  onProgress?: (received: number, total: number) => void
  signal?: AbortSignal
}

interface Piece {
  size: number
  length: number
  content: string
  mtime: number
}

function decode(content: string): Uint8Array<ArrayBuffer> {
  const binary = atob(content)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

/** What `~/` stands for, only the worker on that machine knows. */
export async function withHome(
  client: IiiClient,
  path: string,
): Promise<string> {
  if (!path.startsWith('~/')) return path
  const { home } = await client.call<{ home?: string | null }>(
    WORKSPACE_ROOTS_FUNCTION_ID,
    {},
  )
  // An IDE from before links to `~/` doesn't say.
  if (!home) throw new Error('The home folder is not known. Update the IDE.')
  return home.replace(/\/$/, '') + path.slice(1)
}

/** Rejects when the file can't be read; null when aborted. */
export async function readFileBlob(
  path: string,
  type: string,
  { onProgress, signal }: DownloadOptions = {},
): Promise<Blob | null> {
  const client = await getIiiClient()
  const absolute = await withHome(client, path)
  const read = (offset: number) =>
    client
      .call<Piece>('shell::workspace::read-bytes', {
        path: absolute,
        offset,
        length: PIECE_BYTES,
      })
      .catch((cause: unknown) => {
        // The worker's own words are advice for an agent.
        if (!/\bC211\b/.test(errorMessage(cause))) throw cause
        throw new Error(
          'This file is not there any more, or iii may not read it.',
        )
      })
  const first = await read(0)
  if (first.size > DOWNLOAD_MAX_BYTES) {
    throw new Error('This file is larger than 512 MB, too large to load.')
  }
  const parts = [decode(first.content)]
  let received = first.length
  while (received < first.size) {
    if (signal?.aborted) return null
    onProgress?.(received, first.size)
    const piece = await read(received)
    if (
      piece.mtime !== first.mtime ||
      piece.size !== first.size ||
      piece.length === 0
    ) {
      throw new Error('The file changed while it was read. Try again.')
    }
    parts.push(decode(piece.content))
    received += piece.length
  }
  return signal?.aborted ? null : new Blob(parts, { type })
}

/** Rejects when the file can't be read; resolves without saving when aborted. */
export async function downloadFile(
  path: string,
  options?: DownloadOptions,
): Promise<void> {
  const blob = await readFileBlob(path, 'application/octet-stream', options)
  if (blob) saveBlob(blob, path.slice(path.lastIndexOf('/') + 1))
}
