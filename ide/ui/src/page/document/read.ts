/* An Office file, an e-book or a rich text as Markdown, by the `document`
   worker.

   It gets the bytes this page has read, never a path: a call from the console
   carries no scope, so by path that worker would open any file on the machine,
   also one the IDE itself may not read. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { type PreparedText, prepareText } from './text'

export type DocumentProblem = 'missing' | 'locked' | 'unknown' | 'broken' | 'large' | 'silent' | 'failed'

/** Why a file cannot be shown; `message` is the worker's own word for it. */
export class DocumentError extends Error {
  constructor(
    readonly problem: DocumentProblem,
    message: string = problem,
  ) {
    super(message)
  }
}

export interface DocumentText extends PreparedText {
  /** Pictures and other things in the file. */
  assets: number
}

export interface DocumentPictures {
  sources: string[]
  /** Pictures in the file, also those not among `sources`. */
  total: number
}

/** The bytes go as base64 in one message, which the engine takes to 64 MiB. */
export const DOCUMENT_MAX_BYTES = 32 * 1024 * 1024
/** What is shown of the text, and what is read of it: its notes stand at the
    very end. */
export const DOCUMENT_CHARS = 100_000
const READ_CHARS = 1_000_000
const TIMEOUT_MS = 120_000
/** The engine sends a page at most 16 MiB in one message, and base64 makes a
    third more of these. */
export const PICTURE_BYTES = 11 * 1024 * 1024

/** By default the worker leaves out a picture larger than this, and says so. */
const WORKER_PICTURE_BYTES = 8 * 1024 * 1024

/** What is drawn. Others (EMF, TIFF) are only counted, and so is an SVG: a
    small one can describe a billion elements. */
const DRAWN = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/bmp'])

export function toBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).split(',', 2)[1] ?? '')
    reader.onerror = () => reject(reader.error ?? new Error('The file could not be read.'))
    reader.readAsDataURL(blob)
  })
}

export function isMissingFunction(error: unknown): boolean {
  return /not registered|not_found|function .* not found/i.test(errorMessage(error))
}

/** The worker answers in sentences, one for each thing that can be wrong. */
export function problemOf(error: unknown): DocumentError {
  if (error instanceof DocumentError) return error
  const message = errorMessage(error)
  const is = (pattern: RegExp) => pattern.test(message)
  if (isMissingFunction(error)) return new DocumentError('missing', message)
  if (is(/encrypted/i)) return new DocumentError('locked', message)
  if (is(/safety limit|max_input_bytes|too[ _]large/i)) return new DocumentError('large', message)
  if (is(/timed out|timeout|invocation stopped/i)) return new DocumentError('silent', message)
  if (is(/cannot be converted|pass `format`/i)) return new DocumentError('unknown', message)
  if (is(/structurally unusable|incomplete/i)) return new DocumentError('broken', message)
  return new DocumentError('failed', message)
}

async function ask<T>(host: Host, id: string, blob: Blob, name: string, more: Record<string, unknown>): Promise<T> {
  try {
    const source = { bytes_base64: await toBase64(blob), file_name: name.slice(name.lastIndexOf('/') + 1) }
    return await host.iii.call<T>(id, { ...source, ...more }, { timeoutMs: TIMEOUT_MS })
  } catch (error) {
    throw problemOf(error)
  }
}

export async function readDocument(host: Host, blob: Blob, name: string): Promise<DocumentText> {
  const answer = await ask<{ body?: { text?: unknown; truncated?: unknown }; asset_count?: unknown }>(
    host,
    'document::to-markdown',
    blob,
    name,
    { max_chars: READ_CHARS },
  )
  const text = answer?.body?.text
  if (typeof text !== 'string') throw new DocumentError('failed', 'The document worker gave no text.')
  const prepared = prepareText(text, DOCUMENT_CHARS)
  return {
    ...prepared,
    cut: prepared.cut || answer.body?.truncated === true,
    assets: typeof answer.asset_count === 'number' ? answer.asset_count : 0,
  }
}

interface Assets {
  assets?: { media_type?: unknown; size_bytes?: unknown; bytes_base64?: unknown }[]
  total_count?: unknown
}

/** The pictures that fit into one message: first what there is, then the bytes
    of the first ones. */
export async function readPictures(host: Host, blob: Blob, name: string): Promise<DocumentPictures> {
  const images = { media_type_prefix: 'image/' }
  const list = await ask<Assets>(host, 'document::extract-assets', blob, name, { ...images, include_bytes: false })
  const found = Array.isArray(list?.assets) ? list.assets : []
  const total = typeof list?.total_count === 'number' ? list.total_count : found.length
  /** How many of the first ones fit, when those over `most` are left out. */
  const fitting = (most: number): number => {
    let left = PICTURE_BYTES
    let count = 0
    for (const { size_bytes: size } of found) {
      if (typeof size === 'number' && size <= most) left -= size
      if (left < 0) break
      count++
    }
    return count
  }
  const read = (count: number) => (count === 0 ? null : ask<Assets>(host, 'document::extract-assets', blob, name, { ...images, max_assets: count }))
  const count = fitting(WORKER_PICTURE_BYTES)
  const answer = await read(count)?.catch((error) => {
    // The worker's limit is a setting: with a higher one it sends the large
    // ones too, and the answer is more than a page can take.
    const fewer = fitting(Number.POSITIVE_INFINITY)
    if (fewer === count) throw error
    return read(fewer)
  })
  if (!answer) return { sources: [], total }
  const sources: string[] = []
  for (const { media_type: type, bytes_base64: bytes } of Array.isArray(answer?.assets) ? answer.assets : []) {
    if (typeof type === 'string' && DRAWN.has(type) && typeof bytes === 'string' && /^[A-Za-z0-9+/]+={0,2}$/.test(bytes)) {
      sources.push(`data:${type};base64,${bytes}`)
    }
  }
  return { sources, total }
}
