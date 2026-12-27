import type { FileInfo } from './api'
import type { ChatModel } from './model'

/** A part of a file, as `chat-client::file::add` takes and `file::get` gives them. */
const PART = 1024 * 1024
/** Bytes of opened pictures and files kept for scrolling back. */
const KEEP = 96 * 1024 * 1024

function toBase64(bytes: Uint8Array): string {
  let text = ''
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(text)
}

function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

async function dimensions(file: File): Promise<{ width?: number; height?: number }> {
  if (!file.type.startsWith('image/')) return {}
  try {
    const picture = await createImageBitmap(file)
    const { width, height } = picture
    picture.close()
    return { width, height }
  } catch {
    return {}
  }
}

export async function upload(
  model: ChatModel,
  conversation: string,
  file: File,
  onProgress: (part: number) => void,
  signal: AbortSignal,
): Promise<FileInfo> {
  const size = await dimensions(file)
  const id = crypto.randomUUID?.() ?? uuid()
  const about = { conversation, name: file.name || 'file', mime: file.type || 'application/octet-stream', ...size }
  for (let at = 0; ; at += PART) {
    signal.throwIfAborted()
    const data = toBase64(new Uint8Array(await file.slice(at, at + PART).arrayBuffer()))
    const more = at + PART < file.size
    const added = await model.call<{ file: FileInfo | null }>('file::add', { ...about, data, upload: id, more })
    onProgress(Math.min(1, (at + PART) / Math.max(1, file.size)))
    if (added.file) return added.file
    if (!more) throw new Error('The file did not arrive whole. Try again.')
  }
}

/** `crypto.randomUUID` is only there on https and localhost; an ADE is often reached by address. */
function uuid(): string {
  const b = crypto.getRandomValues(new Uint8Array(16))
  b[6] = (b[6] & 0x0f) | 0x40
  b[8] = (b[8] & 0x3f) | 0x80
  const hex = [...b].map((x) => x.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

const opened = new Map<string, Promise<Blob>>()
const sizes = new Map<string, number>()

/** The content of a file, read once while it is among the last ones looked at. */
export function content(
  model: ChatModel,
  message: string,
  file: FileInfo,
  onProgress?: (part: number) => void,
): Promise<Blob> {
  const known = opened.get(file.id)
  if (known) {
    opened.delete(file.id)
    opened.set(file.id, known)
    return known
  }
  const read = async () => {
    const parts: Uint8Array<ArrayBuffer>[] = []
    for (let part = 0, count = 1; part < count; part++) {
      const got = await model.call<{ data: string; parts: number }>('file::get', { message, file: file.id, part })
      count = got.parts
      parts.push(fromBase64(got.data))
      onProgress?.((part + 1) / count)
    }
    return new Blob(parts, { type: isPicture(file) ? file.mime : 'application/octet-stream' })
  }
  const blob = read()
  opened.set(file.id, blob)
  sizes.set(file.id, file.size)
  blob.catch(() => opened.delete(file.id))
  let total = [...opened.keys()].reduce((sum, id) => sum + (sizes.get(id) ?? 0), 0)
  for (const id of opened.keys()) {
    if (total <= KEEP || id === file.id) break
    total -= sizes.get(id) ?? 0
    opened.delete(id)
  }
  return blob
}

const PICTURES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/avif'])
/** Shown in place. An SVG is not: it is a document that can carry anything. */
export const isPicture = (file: FileInfo) => PICTURES.has(file.mime.toLowerCase())

export function save(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}
