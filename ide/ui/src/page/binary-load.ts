/* Reading a file that is shown from its bytes, unless a look at them says that
   its name is wrong about it. */

import type { Host } from '@iii-dev/console-ui'
import { DOCUMENT_MAX_BYTES } from './document/read'
import type { EditorCacheEntry } from './EditorPane'
import { type FileBytes, FileRefused, type ReadBytesOptions, readFileBytes } from './file-bytes'
import type { BinaryKind } from './file-kinds'
import { dataElsewhere } from './film-source'
import { BINARY_PREVIEW_MAX_BYTES } from './large-file'

/** Text has none of these; other files have one in their first few bytes. Tab,
    line ends, form feed and escape (terminal colours) are fine. */
const isControl = (byte: number) => byte < 32 && byte !== 27 && !(byte >= 9 && byte <= 13)

const SAMPLE_BYTES = 64 * 1024

/** A JPEG can begin with a long comment that has no such byte. */
const isJpeg = (bytes: Uint8Array) => bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff

class PlainText extends Error {}

/** The bytes of a file, or null for one of plain text, which the editor shows
    and saves whatever its name: a Git LFS pointer called `film.mp4`, a table
    of HTML called `.xls`. */
export async function readBinaryFile(
  host: Host,
  path: string,
  file: { kind: BinaryKind; mime: string },
  options: Pick<ReadBytesOptions, 'signal' | 'onProgress'> = {},
): Promise<FileBytes | null> {
  const inspect = (first: Uint8Array, size: number) => {
    if (size === 0) throw new FileRefused('It is empty.')
    if (file.kind === 'document') {
      inspectDocument(first)
      return
    }
    if (file.kind === 'pdf') {
      // It says what it is near its beginning, and can be all text.
      if (new TextDecoder().decode(first.subarray(0, 1024)).includes('%PDF-')) return
      if (first.subarray(0, SAMPLE_BYTES).some(isControl)) throw new FileRefused('It is no PDF, or its beginning is damaged.')
    }
    if (!isJpeg(first) && !first.subarray(0, SAMPLE_BYTES).some(isControl)) throw new PlainText()
    // Players go by a file's content, not its name: a playlist called
    // `film.mp4` would make them fetch whatever it lists.
    if ((file.kind === 'audio' || file.kind === 'video') && new TextDecoder().decode(first.subarray(0, 1024)).includes('#EXTM3U')) {
      throw new FileRefused('It is a playlist: it holds no sound or video, only the addresses of other files, which are not loaded here.')
    }
  }
  try {
    const bytes = await readFileBytes(host, path, file.mime, { ...options, inspect, maxBytes: file.kind === 'document' ? DOCUMENT_MAX_BYTES : BINARY_PREVIEW_MAX_BYTES })
    const elsewhere = file.kind === 'audio' || file.kind === 'video' ? dataElsewhere(new DataView(await bytes.blob.arrayBuffer())) : null
    if (elsewhere !== null) throw new FileRefused(elsewhere)
    return bytes
  } catch (error) {
    if (error instanceof PlainText) return null
    throw error
  }
}

/** ZIP, the container of Office before 2007, and rich text. A column of a table
    can be called `PK`. */
const DOCUMENT_STARTS = [[0x50, 0x4b, 3, 4], [0x50, 0x4b, 5, 6], [0xd0, 0xcf, 0x11, 0xe0], [...'{\\rtf'].map((char) => char.charCodeAt(0))]

/** Tables are often saved as text under the name of a workbook. */
function inspectDocument(first: Uint8Array) {
  const begins = (start: number[]) => start.every((byte, at) => first[at] === byte)
  if (DOCUMENT_STARTS.some(begins)) return
  if (begins([0xff, 0xfe]) || begins([0xfe, 0xff])) {
    throw new FileRefused('It is text in another encoding (UTF-16) under the name of a document. Saved as UTF-8, it opens here as text.')
  }
  const sample = first.subarray(0, SAMPLE_BYTES)
  let controls = 0
  for (const byte of sample) if (isControl(byte)) controls++
  // One stray NUL does not make a document of a text.
  if (controls <= Math.max(1, sample.length / 100)) throw new PlainText()
}

/** Put a file's new bytes into its entry, the reader's place kept. Returns the
    address of the old ones, for the page to revoke. */
export function refreshBinaryEntry(entry: EditorCacheEntry, bytes: FileBytes, createObjectUrl: (blob: Blob) => string): string | null {
  const old = entry.file
  if (!old) return null
  entry.size = bytes.size
  entry.file = { kind: old.kind, url: createObjectUrl(bytes.blob), blob: bytes.blob }
  entry.previewState = { place: entry.previewState?.place }
  entry.stale = false
  return old.url
}
