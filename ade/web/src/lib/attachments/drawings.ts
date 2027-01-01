/**
 * What was drawn on a draft's picture, until the message is sent.
 *
 * The draft holds the painted picture, a file like any other. The original and
 * its marks are kept beside it, in this tab, so that the picture can be opened
 * again with every mark. They go when the painted file does.
 */

import type { Drawing } from '@iii-workers/draw'
import type { Attachment } from '@/types/chat'
import { attachmentsFromFiles } from './from-files'

export interface DrawnOn {
  original: File
  /** What the chip was called before anything was drawn. */
  name: string
  drawing: Drawing | null
}

const drawnOn = new WeakMap<File, DrawnOn>()

/**
 * Marks that aren't on the picture yet, by the file the chip holds. They stay
 * when the dialog goes without being closed, as with another chat opened by
 * keyboard, and `waiting` has the composer open it again. After a failed
 * painting they only wait for the pencil.
 */
const unpainted = new WeakMap<
  File,
  { drawing: Drawing | null; waiting: boolean }
>()

export const keepMarks = (
  file: File,
  drawing: Drawing | null,
  waiting: boolean,
) => void unpainted.set(file, { drawing, waiting })
export const forgetMarks = (file: File) => void unpainted.delete(file)
export const hasUnpaintedMarks = (file: File) => unpainted.has(file)
export const waitsForItsMarks = ({ file }: Attachment) =>
  file !== undefined && unpainted.get(file)?.waiting === true

/** Whether a draft's chip can be drawn on: a picture whose bytes are here. */
export const canDrawOn = ({ file, type }: Attachment) =>
  file !== undefined && type.startsWith('image/')

/** The picture to draw on, never a painted one, with the marks it has. */
export function originalOf(attachment: Attachment & { file: File }): DrawnOn {
  const { file, name } = attachment
  const known = drawnOn.get(file) ?? { original: file, name, drawing: null }
  const kept = unpainted.get(file)
  return kept ? { ...known, drawing: kept.drawing } : known
}

const ENDINGS: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
}

/** `name` with the ending of what the picture is now: a WebP comes out as JPEG. */
export function namedAs(name: string, type: string): string {
  const ending = ENDINGS[type]
  if (!ending) return name
  const at = name.lastIndexOf('.')
  const known = name.slice(at + 1).toLowerCase()
  if (known === ending || (ending === 'jpg' && known === 'jpeg')) return name
  return `${at > 0 ? name.slice(0, at) : name}.${ending}`
}

/**
 * The chip for the original with `drawing` on it. A chip of its own: the draft
 * would give the old one its stored copy back. Without marks it is the
 * original again. Rejects when the picture can't be painted.
 */
export async function drawnAttachment(
  { original, name }: DrawnOn,
  drawing: Drawing | null,
): Promise<Attachment> {
  if (!drawing) {
    const [back] = await attachmentsFromFiles([original])
    return { ...back, name }
  }
  const { paint } = await import('@iii-workers/draw')
  const painted = await paint(original, drawing, { notes: false })
  const file = new File([painted], namedAs(name, painted.type), {
    type: painted.type,
  })
  drawnOn.set(file, { original, name, drawing })
  const [attachment] = await attachmentsFromFiles([file])
  return attachment
}
