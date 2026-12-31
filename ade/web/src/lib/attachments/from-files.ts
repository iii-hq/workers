/**
 * One file → one attachment, however it arrived.
 *
 * The composer takes files three ways — the paperclip, a drag onto the panel,
 * a paste — and all three have to produce the same thing, or a screenshot
 * pasted in behaves differently from the same screenshot picked from a dialog.
 */

import { uid } from '@/hooks/use-conversations'
import type { Attachment } from '@/types/chat'
import { imageMimeOf, isImageAttachment } from './images'

/** Largest file read for a chip preview. Beyond this the chip shows an icon. */
const MAX_PREVIEW_BYTES = 1_000_000

/**
 * A data URL for the chip, for the two kinds where it is worth having: a
 * thumbnail of an image, and the first bytes of a text file. Never fails a
 * pick — a preview that cannot be read is simply absent. Exported so a chip
 * rebuilt from stored bytes (a parked draft after a refresh) gets the same
 * thumbnail as a fresh pick.
 */
export function readPreview(file: File): Promise<string | undefined> {
  if (file.size > MAX_PREVIEW_BYTES) return Promise.resolve(undefined)
  if (!/^(image|text)\//.test(file.type)) return Promise.resolve(undefined)
  return new Promise((resolve) => {
    const reader = new FileReader()
    reader.onload = () =>
      resolve(typeof reader.result === 'string' ? reader.result : undefined)
    reader.onerror = () => resolve(undefined)
    reader.readAsDataURL(file)
  })
}

/**
 * Build attachments for a set of picked, dropped or pasted files.
 *
 * The `File` is kept on the attachment so the send path can hand the bytes to
 * whichever worker reads that kind. It is browser-only and never persisted: a
 * conversation reloaded from history keeps the chip, not the document.
 */
export async function attachmentsFromFiles(
  files: File[],
): Promise<Attachment[]> {
  return Promise.all(
    files.map(async (file) => ({
      id: uid(),
      name: nameOf(file),
      size: file.size,
      type: typeOf(file),
      dataUrl: await readPreview(file),
      file,
    })),
  )
}

/** A picture dragged out of an archive has no type; its name still says it. */
function typeOf({ name, type }: Pick<File, 'name' | 'type'>): string {
  if (type) return type
  const nameless = { id: '', name, size: 0, type }
  return isImageAttachment(nameless)
    ? imageMimeOf(nameless)
    : 'application/octet-stream'
}

/**
 * A pasted screenshot arrives as `image.png` on every platform, which makes
 * three of them indistinguishable in the chip strip. Only a genuinely nameless
 * file gets a generated name; a real one keeps its own.
 */
function nameOf(file: File): string {
  if (file.name) return file.name
  const extension = file.type.split('/')[1] ?? 'bin'
  return `pasted.${extension}`
}

/**
 * The largest file the composer attaches: session-manager's default
 * `max_attachment_bytes`. Anything bigger would only fail at send, after the
 * message is already in the transcript, so it is turned away at attach.
 */
export const MAX_ATTACHMENT_BYTES = 50 * 1024 * 1024

/**
 * Pictures are capped lower: the send path downscales them before the model
 * sees them, and past this size it refuses to decode one in the browser
 * (`MAX_SOURCE_IMAGE_BYTES`).
 */
export const MAX_ATTACHMENT_IMAGE_BYTES = 32 * 1024 * 1024

export function attachmentLimit(type: string): number {
  return type.startsWith('image/')
    ? MAX_ATTACHMENT_IMAGE_BYTES
    : MAX_ATTACHMENT_BYTES
}

/** `72 MB`, the way the limit itself is written. */
export function formatMegabytes(bytes: number): string {
  const mb = bytes / (1024 * 1024)
  return `${mb < 10 ? mb.toFixed(1).replace(/\.0$/, '') : Math.round(mb)} MB`
}

/**
 * Splits picked files into the ones that fit and a sentence about the ones
 * that do not, written to say what to do — or `null` when all fit.
 */
export function splitOversized<
  T extends { name: string; size: number; type: string },
>(items: T[]): { fit: T[]; notice: string | null } {
  const fit: T[] = []
  const over: T[] = []
  for (const item of items) {
    ;(item.size > attachmentLimit(typeOf(item)) ? over : fit).push(item)
  }
  if (over.length === 0) return { fit, notice: null }
  if (over.length === 1) {
    const [only] = over
    const type = typeOf(only)
    return {
      fit,
      notice: `${only.name} is ${formatMegabytes(only.size)}. ${
        type.startsWith('image/') ? 'Pictures' : 'Files'
      } can be up to ${formatMegabytes(attachmentLimit(type))}, so it was not attached.`,
    }
  }
  return {
    fit,
    notice: `${over.length} files were not attached: ${over
      .map((item) => item.name)
      .join(', ')}. Files can be up to ${formatMegabytes(
      MAX_ATTACHMENT_BYTES,
    )} and pictures up to ${formatMegabytes(MAX_ATTACHMENT_IMAGE_BYTES)}.`,
  }
}

/** A sentence about folders somebody tried to attach; `null` for none. */
export function foldersNotice(names: readonly string[]): string | null {
  if (names.length === 0) return null
  return names.length === 1
    ? `${names[0]} is a folder, so it was not attached. Attach the files in it, or write its path in your message.`
    : `${names.length} folders were not attached: ${names.join(', ')}. Attach the files in them, or write their paths in your message.`
}
