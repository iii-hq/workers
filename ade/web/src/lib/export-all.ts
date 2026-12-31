/**
 * Every chat of the engine in one zip, for a person who takes their history
 * elsewhere: each chat as Markdown to read and as JSON to convert, and the
 * files that were attached to it. Archived chats, automations and sub-agents
 * are chats too.
 */

import { base64ToBytes } from '@/lib/attachments/store'
import { errText } from '@/lib/errors'
import { loadExportRedactor, type RedactMessages } from '@/lib/export-redaction'
import {
  conversationToMarkdown,
  sentText,
  timestampSlug,
} from '@/lib/export-session'
import {
  fetchTranscript,
  getAttachment,
  listEverySession,
} from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment, Message } from '@/types/chat'

/** Chats read at the same time. */
const CONCURRENCY = 4
const PAGE_TIMEOUT_MS = 30_000
/** One piece of an attached file: a phone's socket takes 12 MiB a message. */
const PIECE_BYTES = 4 * 1024 * 1024
/** What a zip can count without its 64-bit form, which fflate does not write. */
const MAX_ENTRIES = 65_535
const MAX_BYTES = 0xffff_ffff
const TOO_LARGE =
  'Your chats do not fit in one zip file. Export them one by one.'
/** Characters of a title in a file name; Windows stops a path at 260. */
const TITLE_CHARS = 60

export interface ExportAllProgress {
  done: number
  total: number
}

export interface ExportAllResult {
  blob: Blob
  filename: string
  /** Chats and attached files that could not be read, by name. */
  missing: string[]
}

/** Characters some file system refuses, and control characters. */
// biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is removed.
const UNSAFE = /[\u0000-\u001f\u007f<>:"/\\|?*]+/g

export function safeFileName(name: string, fallback: string): string {
  const safe = name.replace(UNSAFE, ' ').replace(/\s+/g, ' ')
  // A leading dot hides the file, and Windows drops a trailing one.
  return safe.replace(/^[. ]+|[. ]+$/g, '') || fallback
}

/** `name`, or `name (2)` when it is taken; case does not tell files apart. */
export function uniqueName(taken: Set<string>, name: string): string {
  const dot = name.lastIndexOf('.')
  const [stem, extension] =
    dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, '']
  let free = name
  for (let n = 2; taken.has(free.toLowerCase()); n++) {
    free = `${stem} (${n})${extension}`
  }
  taken.add(free.toLowerCase())
  return free
}

function chatName(meta: SessionMeta): string {
  const day = new Date(meta.created_at).toISOString().slice(0, 10)
  const title = Array.from(safeFileName(meta.title, 'Untitled'))
    .slice(0, TITLE_CHARS)
    .join('')
    .trim()
  return `${day} ${title}`
}

const attachmentsOf = (message: Message): Attachment[] =>
  message.role === 'user'
    ? (message.attachments ?? [])
    : message.role === 'assistant'
      ? (message.pictures ?? [])
      : []

/** The bytes of an attached file, or `null` when the chat only names it. */
async function attachmentBytes(
  sessionId: string,
  attachment: Attachment,
  signal: AbortSignal,
): Promise<Uint8Array[] | null> {
  if (!attachment.attachmentId) {
    // Sent before the store kept originals: the message has the only copy.
    // With an id, an inline picture may be a smaller one made for the model.
    const { dataUrl } = attachment
    return dataUrl
      ? [base64ToBytes(dataUrl.slice(dataUrl.indexOf(',') + 1))]
      : null
  }
  const pieces: Uint8Array[] = []
  let read = 0
  for (;;) {
    signal.throwIfAborted()
    const piece = await getAttachment({
      session_id: sessionId,
      attachment_id: attachment.attachmentId,
      offset: read,
      length: PIECE_BYTES,
    })
    if (typeof piece?.data !== 'string') throw new Error('The file is gone')
    const bytes = base64ToBytes(piece.data)
    pieces.push(bytes)
    read += bytes.length
    // An older session-manager ignores `offset` and answers the whole file.
    if (piece.offset === undefined || read >= piece.attachment.size) {
      return pieces
    }
    if (bytes.length === 0) throw new Error('The file is cut off')
  }
}

const iso = (ms: number) => new Date(ms).toISOString()

/**
 * The JSON a converter reads: iii's words, none of the ADE's own state. Its
 * contract is `ade/docs/iii-chat.schema.json`; a change to it that breaks a
 * reader raises `version`.
 */
export function chatToJson(
  meta: SessionMeta,
  messages: Message[],
  saved: ReadonlyMap<Attachment, { path: string; size: number }>,
): string {
  const files = (message: Message) => {
    const attachments = attachmentsOf(message).map((attachment) => ({
      name: attachment.name,
      type: attachment.type,
      size: saved.get(attachment)?.size ?? attachment.size,
      file: saved.get(attachment)?.path,
    }))
    return attachments.length > 0 ? { attachments } : {}
  }
  const metadata = meta.metadata ?? {}
  const chat = {
    format: 'iii-chat',
    version: 1,
    id: meta.session_id,
    parent_id: metadata.parent_session_id ?? metadata.side_chat_of,
    title: meta.title,
    description: meta.description || undefined,
    kind: meta.kind,
    model: metadata.model,
    archived: typeof metadata.archived_at === 'number' || undefined,
    created_at: iso(meta.created_at),
    updated_at: iso(meta.updated_at),
    messages: messages.map((message) => {
      const created_at = iso(message.createdAt)
      switch (message.role) {
        case 'user':
          return {
            role: 'user',
            // Written by an observer or another agent, not typed.
            automated:
              message.notification ||
              message.reaction ||
              message.spawn ||
              message.validation ||
              undefined,
            text: sentText(message),
            ...files(message),
            created_at,
          }
        case 'assistant':
          return {
            role: 'assistant',
            model: message.model,
            text: message.content,
            ...files(message),
            created_at,
          }
        case 'thought':
          return { role: 'thinking', text: message.content, created_at }
        case 'function-call':
          return {
            role: 'function_call',
            function: message.functionId,
            description: message.description,
            input: message.input,
            output: message.output,
            created_at,
          }
        case 'system':
          return {
            role: 'system',
            kind: message.kind,
            text: message.content,
            note: message.note?.text,
            created_at,
          }
      }
      return message satisfies never
    }),
  }
  return `${JSON.stringify(chat, null, 2)}\n`
}

export async function exportAllChats({
  signal,
  onProgress,
}: {
  signal: AbortSignal
  onProgress: (progress: ExportAllProgress) => void
}): Promise<ExportAllResult> {
  const [{ strToU8, Zip, ZipDeflate, ZipPassThrough }, redact, sessions] =
    await Promise.all([
      import('fflate'),
      loadExportRedactor(),
      listEverySession(),
    ])
  signal.throwIfAborted()

  // The zip is written as the chats arrive, so only its compressed bytes
  // stay in memory, never every transcript.
  const zipped: Uint8Array<ArrayBuffer>[] = []
  let zippedBytes = 0
  let entries = 0
  const zip = new Zip((error, chunk) => {
    if (error) throw error
    zipped.push(chunk as Uint8Array<ArrayBuffer>)
    zippedBytes += chunk.length
  })
  const root = `iii-chats-${timestampSlug()}`
  const add = (path: string, content: string | Uint8Array[], at: number) => {
    entries += 1
    const size =
      typeof content === 'string'
        ? content.length
        : content.reduce((sum, piece) => sum + piece.length, 0)
    if (entries > MAX_ENTRIES || zippedBytes + size > MAX_BYTES) {
      full = true
      throw new Error(TOO_LARGE)
    }
    // What is attached is mostly compressed already: pictures, PDFs.
    const file =
      typeof content === 'string'
        ? new ZipDeflate(`${root}/${path}`, { level: 6 })
        : new ZipPassThrough(`${root}/${path}`)
    file.mtime = at
    zip.add(file)
    if (typeof content === 'string') file.push(strToU8(content), true)
    else {
      for (const piece of content) file.push(piece)
      file.push(new Uint8Array(), true)
    }
  }

  const missing: string[] = []
  const names = new Set<string>()
  /** No room for another file: going on would only skip the rest. */
  let full = false
  let read = 0
  let lastError: unknown

  const exportOne = async (meta: SessionMeta, redactAll: RedactMessages) => {
    const items = await fetchTranscript(meta.session_id, {
      timeoutMs: PAGE_TIMEOUT_MS,
      signal,
    })
    const messages = redactAll(transcriptToMessages(items, meta.session_id))
    // A chat that was opened and never written in.
    if (messages.length === 0) return
    const name = uniqueName(names, chatName(meta))

    const saved = new Map<Attachment, { path: string; size: number }>()
    const fileNames = new Set<string>()
    for (const attachment of messages.flatMap(attachmentsOf)) {
      try {
        const bytes = await attachmentBytes(meta.session_id, attachment, signal)
        if (!bytes) continue
        const file = uniqueName(
          fileNames,
          safeFileName(attachment.name, 'file'),
        )
        const path = `files/${name}/${file}`
        add(path, bytes, meta.updated_at)
        const size = bytes.reduce((sum, piece) => sum + piece.length, 0)
        saved.set(attachment, { path, size })
      } catch (error) {
        if (full) throw error
        signal.throwIfAborted()
        missing.push(`${attachment.name} (${meta.title || 'Untitled'})`)
      }
    }
    const markdown = conversationToMarkdown({
      id: meta.session_id,
      title: meta.title || 'Untitled',
      model:
        typeof meta.metadata?.model === 'string' ? meta.metadata.model : null,
      createdAt: meta.created_at,
      updatedAt: meta.updated_at,
      messages,
    })
    add(`markdown/${name}.md`, markdown, meta.updated_at)
    add(`json/${name}.json`, chatToJson(meta, messages, saved), meta.updated_at)
  }

  const queue = [...sessions]
  let done = 0
  onProgress({ done, total: sessions.length })
  const worker = async () => {
    for (let meta = queue.shift(); meta; meta = queue.shift()) {
      signal.throwIfAborted()
      try {
        await exportOne(meta, redact)
        read += 1
      } catch (error) {
        signal.throwIfAborted()
        if (full) throw error
        lastError = error
        missing.push(meta.title || 'Untitled')
      }
      done += 1
      onProgress({ done, total: sessions.length })
    }
  }
  await Promise.all(Array.from({ length: CONCURRENCY }, worker))

  if (names.size === 0) {
    throw new Error(
      read === 0 && lastError ? errText(lastError) : 'There are no chats yet.',
    )
  }
  // The names and headers between the files count too.
  if (zippedBytes > MAX_BYTES) throw new Error(TOO_LARGE)
  zip.end()
  return {
    blob: new Blob(zipped, { type: 'application/zip' }),
    filename: `${root}.zip`,
    missing,
  }
}
