/**
 * The picture an agent read, drawn from the file itself.
 *
 * Claude Code's calls used to reach the chat with their pictures as the word
 * `[image]`, and a conversation brought in from the terminal still does. The
 * call says which file it read, so the picture is read from disk, as long as
 * the file is the one the agent saw: written after the call, it is another
 * picture, and is never shown as that one.
 */

import type { FunctionCallMessage } from '@/types/chat'
import { type CallFn, callOr } from './shared'

export const READ_BYTES_FUNCTION_ID = 'shell::workspace::read-bytes'
/** Raw bytes a call: a frame stays well under 2 MiB with its base64. */
const CHUNK_BYTES = 1024 * 1024
/** The largest picture Claude Code itself reads is far under this. */
const MAX_BYTES = 16 * 1024 * 1024
/** What stands for a picture in a result's words. */
const PICTURE_WORD = '[image]'

const MIME_OF: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
}

export interface DiskPicture {
  path: string
  mime: string
  /** The latest the agent can have read the file, epoch ms. */
  readBy: number
}

interface ReadBytesResponse {
  content: string
  size: number
  length: number
  /** Unix seconds. */
  mtime: number
}

/** The file changed after the agent read it. */
export class PictureChangedError extends Error {}

/** The picture `message` read, when its result only says that it was one. */
export function pictureRead(
  message: Pick<
    FunctionCallMessage,
    'functionId' | 'input' | 'output' | 'createdAt' | 'settledAt'
  >,
): DiskPicture | undefined {
  if (!message.functionId.endsWith('::Read')) return undefined
  const path = (message.input as { file_path?: unknown } | null)?.file_path
  if (typeof path !== 'string' || !path.startsWith('/')) return undefined
  const mime = MIME_OF[path.slice(path.lastIndexOf('.') + 1).toLowerCase()]
  const content = (message.output as { content?: unknown } | null)?.content
  if (!mime || !Array.isArray(content) || content.length !== 1) return undefined
  if ((content[0] as { text?: unknown } | null)?.text !== PICTURE_WORD)
    return undefined
  return { path, mime, readBy: message.settledAt ?? message.createdAt }
}

/** Names a picture: its file, as the call read it. */
export const diskPictureKey = (picture: DiskPicture): string =>
  `${picture.readBy} ${picture.path}`

/** One read per file and call, shared by every mount of its row. */
const pictures = new Map<string, Promise<string>>()

/** `picture` as a `data:` URL; rejects when the file is gone or changed. */
export function loadDiskPicture(
  picture: DiskPicture,
  invoke?: CallFn,
): Promise<string> {
  const key = diskPictureKey(picture)
  const known = pictures.get(key)
  if (known) return known
  const loading = readPicture(picture, invoke)
  pictures.set(key, loading)
  // A failure to reach the engine is tried again; a changed file stays one.
  loading.catch((error: unknown) => {
    if (!(error instanceof PictureChangedError)) pictures.delete(key)
  })
  return loading
}

async function readPicture(
  { path, mime, readBy }: DiskPicture,
  invoke?: CallFn,
): Promise<string> {
  const call = callOr(invoke)
  let encoded = ''
  let offset = 0
  let size = 1
  while (offset < size) {
    const part = (await call(READ_BYTES_FUNCTION_ID, {
      path,
      offset,
      // Base64 of a multiple of three ends whole, so the parts join.
      length: CHUNK_BYTES - (CHUNK_BYTES % 3),
    })) as ReadBytesResponse
    if (part.mtime * 1000 > readBy) throw new PictureChangedError(path)
    if (part.size > MAX_BYTES || part.length === 0)
      throw new Error(`${path} can't be shown`)
    encoded += part.content
    size = part.size
    offset += part.length
  }
  return `data:${mime};base64,${encoded}`
}
