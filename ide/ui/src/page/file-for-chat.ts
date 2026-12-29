import type { Host } from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import type { EditorCacheEntry } from './EditorPane'
import { readFileBytes } from './file-bytes'
import { imageMimeFromPath } from './file-kinds'

/** What the message box takes by hand: 50 MB, a picture 32 MB. */
const MAX_BYTES = 50 * 1024 * 1024
const MAX_IMAGE_BYTES = 32 * 1024 * 1024

interface OpenFile {
  absPath: string
  relPath: string
  name?: string
  entry: EditorCacheEntry
  draft: string
}

/**
 * The open file as an attachment: the text as it stands in the editor, or the
 * bytes on the disk for a file the editor shows only in part or as a picture.
 * `name` is what the message calls it: the path in the project, which tells
 * two `config.json` apart.
 * Rejects with a sentence for the person when it can't be attached.
 */
export async function fileForChat(
  host: Host,
  { absPath, relPath, name = relPath, entry, draft }: OpenFile,
): Promise<File> {
  const image = imageMimeFromPath(relPath)
  const limit = image ? MAX_IMAGE_BYTES : MAX_BYTES
  const tooLarge = (size: number) =>
    new Error(`It has ${formatBytes(size)}, and a message takes ${image ? 'pictures' : 'files'} of up to ${formatBytes(limit)}.`)
  if (entry.readOnly === null) {
    const file = new File([draft], name, { type: 'text/plain' })
    if (file.size > limit) throw tooLarge(file.size)
    return file
  }
  if (entry.size != null && entry.size > limit) throw tooLarge(entry.size)
  const type = image ?? (/\.pdf$/i.test(relPath) ? 'application/pdf' : '')
  const { blob } = await readFileBytes(host, absPath, type, { maxBytes: limit })
  return new File([blob], name, { type })
}

/**
 * Adds the open file to the message and answers with what to tell the person.
 * `chat` is the chat the page belongs to now, null for none, undefined once
 * the page is gone. A large file takes a while to read: it goes to the chat
 * the person pressed the button for, or nowhere.
 */
export async function addFileToChat(
  host: Host,
  file: OpenFile & { unsaved: boolean },
  chat: () => string | null | undefined,
): Promise<string> {
  const { absPath, relPath, entry, unsaved } = file
  const pressedFor = chat()
  try {
    const attachment = await fileForChat(host, file)
    if (chat() !== pressedFor) return `${relPath} was not added: the chat changed while the file was read.`
    if (!attachToChat(host, attachment, absPath, pressedFor)) {
      return `${relPath} was not added: more than one chat is open. Close the others and try again.`
    }
    if (entry.readOnly !== null) return `Added ${relPath} to the message, as it is on the disk now.`
    return `Added ${relPath} to the message${unsaved ? ', as it is in the editor, with what is not saved' : ''}.`
  } catch (error: unknown) {
    return `${relPath} was not added. ${errorMessage(error)}`
  }
}

/** Hands `file` to the message box, unsent. False when it isn't clear to which
    chat, or none can take it. */
export function attachToChat(host: Host, file: File, absPath: string, conversationId: string | null | undefined): boolean {
  const compose = host.chat?.compose
  if (!compose) return false
  // Added again, it takes the place of the copy that is still in the message.
  const files = { files: [file], sources: [absPath] }
  const result = compose({ ...files, beside: 'ext:ide', ifUnambiguous: true })
  if (result !== 'ambiguous') return result !== 'unavailable'
  // Several chats are open: the one this page belongs to, if it is one of them.
  return Boolean(conversationId) && compose({ ...files, sessionId: conversationId ?? undefined }) === 'composed'
}
