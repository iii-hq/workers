import type { Host } from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { coderInfo, coderStatFiles } from './coder'
import type { EditorCacheEntry } from './EditorPane'
import { readFileBytes } from './file-bytes'
import { imageMimeFromPath } from './file-kinds'
import { readErrorMessage } from './load-error'
import { basename, dirname } from './paths'
import { isProtectedPath } from './protected-paths'

/** What the message box takes by hand: 50 MB, a picture 32 MB. */
const MAX_BYTES = 50 * 1024 * 1024
const MAX_IMAGE_BYTES = 32 * 1024 * 1024

interface OpenFile {
  absPath: string
  relPath: string
  name?: string
  entry: EditorCacheEntry
  draft: string
  /** It is gone from the disk, and only its text is left. */
  missing?: boolean
}

/** The text of a file that was protected since it was opened stays here. The
    worker says the same of one that is gone, so that one is told by the paths
    that are protected now. */
async function stillReadable(host: Host, absPath: string, missing: boolean): Promise<void> {
  const refused = async () => {
    if (!missing) return !(await coderStatFiles(host, [absPath]))[0]?.success
    const { non_accessible_globs = [], base_paths } = await coderInfo(host)
    return isProtectedPath(basename(absPath), non_accessible_globs, dirname(absPath), base_paths)
  }
  if (await refused()) throw new Error('file not found or not accessible')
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
  { absPath, relPath, name = relPath, entry, draft, missing = false }: OpenFile,
): Promise<File> {
  const image = imageMimeFromPath(relPath)
  const limit = image ? MAX_IMAGE_BYTES : MAX_BYTES
  const tooLarge = (size: number) =>
    new Error(`It has ${formatBytes(size)}, and a message takes ${image ? 'pictures' : 'files'} of up to ${formatBytes(limit)}.`)
  if (entry.readOnly === null) {
    const file = new File([draft], name, { type: 'text/plain' })
    if (file.size > limit) throw tooLarge(file.size)
    await stillReadable(host, absPath, missing)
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
    return `${relPath} was not added. ${readErrorMessage(errorMessage(error))}`
  }
}

/** Hands `file` to the message box, unsent. False when it isn't clear to which
    chat, or none can take it. */
export function attachToChat(host: Host, file: File, absPath: string, conversationId: string | null | undefined): boolean {
  const compose = host.chat?.compose
  if (!compose) return false
  // Added again, it takes the place of the copy that is still in the message.
  const files = { files: [file], sources: [absPath] }
  // The one this page belongs to, if it is open; else the only one that is.
  // An older console says nothing when it has taken it.
  if (conversationId && compose({ ...files, sessionId: conversationId }) !== 'unavailable') return true
  const result = compose({ ...files, beside: 'ext:ide', ifUnambiguous: true })
  return result !== 'ambiguous' && result !== 'unavailable'
}
