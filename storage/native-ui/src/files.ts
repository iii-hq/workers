/** What a call of storage::* put in a bucket, and the files of one answer. */
import type { JsonObject, MessageCall } from '@iii-dev/native-ui'

export type Kind = 'picture' | 'video' | 'file'

export interface Put extends JsonObject {
  bucket: string
  key: string
  /** The object's reference, iii://storage/<bucket>/<key>. */
  uri: string
  kind: Kind
  /** In bytes; null when the call didn't say. */
  size: number | null
  /** The version that was put. */
  etag: string | null
  /** The reference it had before, when the call moved it. */
  from: string | null
}

const PREFIX = 'iii://storage/'
/** What the worker makes a light copy of (`storage::thumbnail`). */
const PICTURES = /\.(png|jpe?g|webp|gif)$/i
const VIDEOS = /\.(mp4|m4v|mov|webm)$/i
/** The largest file that a Video plays in the iii app (the catalogue's limits.maxFileBytes). */
const PLAYS = 100 * 1024 * 1024

/** One part of a reference, escaped as the worker does (src/uri.rs): all but A-Z a-z 0-9 - . _ ~. */
const escaped = (part: string) =>
  encodeURIComponent(part).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)

/** The reference to `key` in `bucket`, or to a folder, whose key ends in a slash. */
export function uriOf(bucket: string, key: string): string {
  return `${PREFIX}${escaped(bucket)}/${key.split('/').map(escaped).join('/')}`.replace(/\.$/, '%2E')
}

/** The bucket and the key that a reference names. */
export function placeOf(uri: unknown): { bucket: string; key: string } | null {
  if (typeof uri !== 'string' || !uri.startsWith(PREFIX)) return null
  try {
    const [bucket, ...key] = uri.slice(PREFIX.length).split('/').map(decodeURIComponent)
    return bucket && key.length ? { bucket, key: key.join('/') } : null
  } catch {
    return null
  }
}

function kindOf(key: string, type: unknown, size: number | null): Kind {
  const said = typeof type === 'string' ? type : ''
  const video = said.startsWith('video/')
  if (/^image\/(png|jpeg|webp|gif)\b/.test(said) || (!video && PICTURES.test(key))) return 'picture'
  return (video || VIDEOS.test(key)) && (size ?? 0) <= PLAYS ? 'video' : 'file'
}

/** The file that a call put, copied or moved; null for a folder, or when neither what was asked nor the answer names it. */
export function putBy({ fn, input, output }: MessageCall): Put | null {
  const out = (output ?? {}) as JsonObject
  const { bucket, key } = input
  const at = typeof bucket === 'string' && typeof key === 'string' ? { bucket, key } : placeOf(out.uri)
  if (!at?.bucket || !at.key || at.key.endsWith('/')) return null
  const size = typeof out.size === 'number' ? out.size : null
  const moved = fn === 'storage::moveObject' && typeof input.source_key === 'string'
  return {
    ...at,
    uri: uriOf(at.bucket, at.key),
    kind: kindOf(at.key, input.content_type, size),
    size,
    etag: typeof out.etag === 'string' ? out.etag : null,
    from: moved ? uriOf(at.bucket, input.source_key as string) : null,
  }
}

/** The files there are after all of it, in the order they came: one put twice is there once, and one that moved is where it went. */
export function filesOf(puts: readonly Put[]): Put[] {
  const files = new Map<string, Put>()
  for (const put of puts) {
    const before = put.from === null ? undefined : files.get(put.from)
    if (before && put.from !== null) files.delete(put.from)
    // A move says no more than its size: what it was stays known.
    files.set(put.uri, before?.kind === put.kind || !before ? put : { ...put, kind: before.kind })
  }
  return [...files.values()]
}

export const nameOf = (file: Put) => file.key.slice(file.key.lastIndexOf('/') + 1)

const UNITS = ['KB', 'MB', 'GB', 'TB']

/** 940 bytes, 48 KB, 6.2 MB: as the app's Storage writes a size. */
export function sizeOf(bytes: number): string {
  if (bytes < 1000) return bytes === 1 ? '1 byte' : `${bytes} bytes`
  let n = bytes
  let unit = -1
  while (n >= 999.5 && unit < UNITS.length - 1) {
    n /= 1000
    unit++
  }
  return `${n < 10 && unit > 0 ? n.toFixed(1).replace(/\.0$/, '') : Math.round(n)} ${UNITS[unit]}`
}

/** The size of all of them together; null when one of them is unknown. */
export function sizeOfAll(files: readonly Put[]): string | null {
  let sum = 0
  for (const file of files) {
    if (file.size === null) return null
    sum += file.size
  }
  return sizeOf(sum)
}

/** Where all of them are: the bucket and the folder they share; the bucket alone, or nothing, when they don't. */
export function sharedPlace(files: readonly Put[]): { bucket: string; folder: string; uri: string } | null {
  const [first, ...rest] = files
  if (!first || rest.some((f) => f.bucket !== first.bucket)) return null
  const folders = files.map((f) => f.key.split('/').slice(0, -1))
  let depth = 0
  while (folders.every((f) => f.length > depth && f[depth] === folders[0][depth])) depth++
  const folder = folders[0].slice(0, depth).join('/')
  return {
    bucket: first.bucket,
    folder,
    uri: folder ? `${uriOf(first.bucket, folder)}/` : PREFIX + escaped(first.bucket),
  }
}

/** 48 KB in shop, 3 files in shop/covers. */
export function words(puts: readonly Put[]): string {
  const files = filesOf(puts)
  if (files.length === 1) return `${nameOf(files[0])}, ${detail(files)}`
  return `${files.length} files, ${detail(files)}: ${files.map(nameOf).join(', ')}`
}

/** What is said of them under their name: how big, and where. */
export function detail(files: readonly Put[]): string {
  const place = sharedPlace(files)
  const where = place && `in ${place.folder ? `${place.bucket}/${place.folder}` : place.bucket}`
  const size = sizeOfAll(files)
  return [size, where ?? 'in more than one bucket'].filter(Boolean).join(' ')
}
