import type { Host } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import type { EditorCacheEntry } from './EditorPane'
import { readFileBytes } from './file-bytes'
import { imageMimeFromPath } from './file-kinds'

/** What the message box takes by hand: 50 MB, a picture 32 MB. */
const MAX_BYTES = 50 * 1024 * 1024
const MAX_IMAGE_BYTES = 32 * 1024 * 1024

/**
 * The open file as an attachment: the text as it stands in the editor, or the
 * bytes on the disk for a file the editor shows only in part or as a picture.
 * Its name is the path in the project, which tells two `config.json` apart.
 * Rejects with a sentence for the person when it can't be attached.
 */
export async function fileForChat(
  host: Host,
  { absPath, relPath, entry, draft }: { absPath: string; relPath: string; entry: EditorCacheEntry; draft: string },
): Promise<File> {
  const image = imageMimeFromPath(relPath)
  const limit = image ? MAX_IMAGE_BYTES : MAX_BYTES
  const tooLarge = (size: number) =>
    new Error(`It has ${formatBytes(size)}, and a message takes ${image ? 'pictures' : 'files'} of up to ${formatBytes(limit)}.`)
  if (entry.readOnly === null) {
    const file = new File([draft], relPath, { type: 'text/plain' })
    if (file.size > limit) throw tooLarge(file.size)
    return file
  }
  if (entry.size != null && entry.size > limit) throw tooLarge(entry.size)
  const type = image ?? (/\.pdf$/i.test(relPath) ? 'application/pdf' : '')
  const { blob } = await readFileBytes(host, absPath, type, { maxBytes: limit })
  return new File([blob], relPath, { type })
}

/** Hands `file` to the message box, unsent. False when it isn't clear to which
    chat, or none can take it. */
export function attachToChat(host: Host, file: File, conversationId: string | null | undefined): boolean {
  const compose = host.chat?.compose
  if (!compose) return false
  const files = [file]
  const result = compose({ files, beside: 'ext:ide', ifUnambiguous: true })
  if (result !== 'ambiguous') return result !== 'unavailable'
  // Several chats are open: the one this page belongs to, if it is one of them.
  return Boolean(conversationId) && compose({ files, sessionId: conversationId ?? undefined }) === 'composed'
}
