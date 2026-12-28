import type { Host } from '@iii-dev/console-ui'
import type { EditorCacheEntry } from './EditorPane'
import { readFileBytes } from './file-bytes'
import { IMAGE_PREVIEW_MAX_BYTES } from './large-file'

/** The last read asked for per picture: an older one that ends later is out
    of date. */
const latest = new WeakMap<EditorCacheEntry, symbol>()

/** Reads an open picture again and puts it in the old one's place, which
    stays on screen until then. False when nothing changed: a file that is gone,
    empty or written while it was read keeps the last picture, and its next
    write asks again. */
export async function refreshImage(
  host: Host,
  absPath: string,
  mime: string,
  entry: EditorCacheEntry,
  urls: { create(blob: Blob): string; release(url: string | null | undefined): void },
  stillOpen: () => boolean,
): Promise<boolean> {
  const mine = Symbol()
  latest.set(entry, mine)
  try {
    const bytes = await readFileBytes(host, absPath, mime, { maxBytes: IMAGE_PREVIEW_MAX_BYTES })
    if (latest.get(entry) !== mine || bytes.size === 0 || !stillOpen()) return false
    const old = entry.image
    entry.image = urls.create(bytes.blob)
    entry.size = bytes.size
    urls.release(old)
    return true
  } catch {
    return false
  }
}
