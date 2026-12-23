/**
 * Files of the worker (catalog.json › media.file): `{fn, payload?, key?}` read part by part through the caller's
 * fakes, never by the script. What can't be used fails with the code of `media.failure`, as in the iii app.
 */

import { catalog, type Json, type JsonObject } from './catalog'

export interface HostFile {
  fn: string
  payload?: JsonObject
  key?: string
}

/** What takes the file: how large it may be, and of which types. */
export type FileUse = 'picture' | 'image' | 'page' | 'text' | 'file'

export interface ReadFile {
  bytes: Uint8Array<ArrayBuffer>
  mime: string
}

const { maxPictureBytes, maxHtmlChars, maxFileBytes, fileChunkBytes } = catalog.limits

const PICTURES = ['image/png', 'image/jpeg', 'image/webp']
/** An Image takes a GIF too, for its first frame. A page and a text are counted in characters once decoded: one is 3 bytes at most. */
const USES: Record<FileUse, { most: number; mimes?: string[] }> = {
  picture: { most: maxPictureBytes, mimes: PICTURES },
  image: { most: maxPictureBytes, mimes: [...PICTURES, 'image/gif'] },
  page: { most: 3 * maxHtmlChars, mimes: ['text/html'] },
  text: { most: 3 * maxHtmlChars },
  file: { most: maxFileBytes },
}

/** The codes with no Try again: asking once more changes nothing (media.failure). */
const FINAL = new Set(['not_found', 'too_big', 'unsupported', 'forbidden'])
export const canRetry = (code: string): boolean => !FINAL.has(code)

export class FileError extends Error {
  readonly code: string
  constructor(code: string, message: string) {
    super(message)
    this.name = 'FileError'
    this.code = code
  }
}

const isObject = (v: unknown): v is JsonObject => v !== null && typeof v === 'object' && !Array.isArray(v)

export function isFile(v: unknown): v is HostFile & JsonObject {
  return isObject(v) && typeof v.fn === 'string'
}

/** Two values of a prop that name the same file read the same. */
export const fileId = (file: HostFile): string => JSON.stringify([file.fn, file.payload ?? {}, file.key ?? null])

function decode(data: unknown): Uint8Array<ArrayBuffer> {
  if (typeof data !== 'string') throw new FileError('bad_answer', 'data is not base64')
  try {
    return Uint8Array.from(atob(data), (c) => c.charCodeAt(0))
  } catch {
    throw new FileError('bad_answer', 'data is not base64')
  }
}

/** The whole file, each part asked once more when it fails. `ask` calls a function of the worker. */
export async function readFile(
  file: HostFile,
  use: FileUse,
  ask: (fn: string, payload: JsonObject) => Promise<Json>,
): Promise<ReadFile> {
  const { most, mimes } = USES[use]
  let whole: Uint8Array<ArrayBuffer> | null = null
  let mime = ''
  const part = async (offset: number): Promise<number> => {
    const answer = await ask(file.fn, { ...file.payload, offset, length: fileChunkBytes })
    if (!isObject(answer)) throw new FileError('bad_answer', `${file.fn} did not answer {data, size, mime}`)
    const { size } = answer
    const bytes = decode(answer.data)
    if (typeof size !== 'number' || !Number.isInteger(size) || size < 0 || typeof answer.mime !== 'string') {
      throw new FileError('bad_answer', `${file.fn} did not answer {data, size, mime}`)
    }
    if (size > most) throw new FileError('too_big', `${size} bytes, and ${most} at most are shown`)
    const type = answer.mime.split(';')[0].trim().toLowerCase()
    if (mimes && !mimes.includes(type)) throw new FileError('unsupported', `${answer.mime} can't be shown`)
    if (
      (whole && whole.length !== size) ||
      offset + bytes.length > size ||
      bytes.length > fileChunkBytes ||
      (!bytes.length && offset < size)
    ) {
      throw new FileError('bad_answer', `${file.fn} answered no part of the file at ${offset}`)
    }
    whole ??= new Uint8Array(size)
    whole.set(bytes, offset)
    mime = type
    return offset + bytes.length
  }
  const twice = async (offset: number) => {
    try {
      return await part(offset)
    } catch (err) {
      if (!canRetry((err as { code?: string })?.code ?? '')) throw err
      return part(offset)
    }
  }
  let at = await twice(0)
  // `part` fills it: the first one that answers makes it as large as the file.
  const bytes = whole as unknown as Uint8Array<ArrayBuffer>
  while (at < bytes.length) at = await twice(at)
  return { bytes, mime }
}

/** A page's or a text's characters: UTF-8, at most limits.maxHtmlChars. */
export function textOf({ bytes }: ReadFile): string {
  let text: string
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
  } catch {
    throw new FileError('unsupported', 'it is no UTF-8 text')
  }
  if (text.length > maxHtmlChars) throw new FileError('too_big', `${text.length} characters`)
  return text
}

/** The bytes as an address an <img> takes, with nothing to give back later. */
export function dataUrl({ bytes, mime }: ReadFile): string {
  let binary = ''
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return `data:${mime};base64,${btoa(binary)}`
}

/** A browser's clipboard takes a picture as PNG alone; where nothing draws (a test) it stays as it is. */
export async function asPng(picture: Blob): Promise<Blob> {
  if (picture.type === 'image/png' || typeof createImageBitmap !== 'function') return picture
  const bitmap = await createImageBitmap(picture).catch((err) => {
    throw new FileError('unsupported', err instanceof Error ? err.message : String(err))
  })
  const canvas = document.createElement('canvas')
  canvas.width = bitmap.width
  canvas.height = bitmap.height
  canvas.getContext('2d')?.drawImage(bitmap, 0, 0)
  return new Promise((resolve) => canvas.toBlob((png) => resolve(png ?? picture), 'image/png'))
}
