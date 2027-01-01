/* An open file that was written on disk: what its tab shows follows, by the
   file's bytes and not by what it was when it was opened. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { readBinaryFile, refreshBinaryEntry } from './binary-load'
import { coderReadFile } from './coder'
import type { EditorCache, EditorCacheEntry } from './EditorPane'
import { readFacts, refreshCleanEditorCacheEntry } from './editor-cache'
import { FileRefused } from './file-bytes'
import { binaryFileOf } from './file-kinds'
import { EDITOR_FULL_READ_BUDGET, isTooLargeError } from './large-file'

export interface FileRefresherOptions {
  host: Host
  cache: EditorCache
  createObjectUrl: (blob: Blob) => string
  releaseUrl: (url: string | null | undefined) => void
}

const isDirty = (entry: EditorCacheEntry) => entry.draft !== entry.savedContent
const isPlaying = (entry: EditorCacheEntry) => (entry.previewState?.place as { playing?: boolean } | undefined)?.playing === true

/** `refresh` reads an open file again and calls `changed` when the pane has to
    look at the cache again. An entry that no longer fits the file is dropped,
    never refilled: the pane then reads the file as what it is now, or says why
    it cannot. Unsaved edits stay, with the revision that keeps a save from
    going over the new file. `isHere` is false once the page or folder is gone.

    A file is read once at a time. What is written meanwhile is read right
    after: a log that never rests is shown again and again, not never. */
export function createFileRefresher({ host, cache, createObjectUrl, releaseUrl }: FileRefresherOptions) {
  /** By file: what to do once its reading is over. */
  const readings = new Map<string, (() => void) | null>()

  return async function refresh(path: string, absPath: string, isHere: () => boolean, changed: () => void): Promise<void> {
    if (readings.has(absPath)) {
      readings.set(absPath, () => void refresh(path, absPath, isHere, changed))
      return
    }
    readings.set(absPath, null)
    if (await readAgain(path, absPath, isHere)) changed()
    const next = readings.get(absPath)
    readings.delete(absPath)
    next?.()
  }

  async function readAgain(path: string, absPath: string, isHere: () => boolean): Promise<boolean> {
    const entry = cache.get(path)
    // It did not open yet: the pane knows whether it is still being read.
    if (entry === undefined) return true
    // The first lines of a large file: there is no whole body to refresh.
    if (entry.window || isDirty(entry)) return false
    const isCurrent = () => {
      if (!isHere() || cache.get(path) !== entry || isDirty(entry)) return false
      // Not taken away while it plays, nor by a pause: the pane reads it again
      // when its tab comes back, or this does at the next write.
      if (isPlaying(entry)) entry.stale = true
      return !isPlaying(entry)
    }
    if (!isCurrent()) return false
    const drop = () => {
      if (!isCurrent()) return false
      cache.delete(path)
      releaseUrl(entry.file?.url)
      return true
    }

    const binary = binaryFileOf(path)
    if (binary) {
      const reading = new AbortController()
      const onProgress = () => {
        if (!isCurrent()) reading.abort()
      }
      try {
        const bytes = await readBinaryFile(host, absPath, binary, { signal: reading.signal, onProgress })
        // Renamed from a picture to a recording, it is shown as that.
        if (bytes !== null && entry.file?.kind === binary.kind) {
          if (!isCurrent()) return false
          releaseUrl(refreshBinaryEntry(entry, bytes, createObjectUrl))
          return true
        }
        // One of the two is text and the other is not.
        if (bytes !== null || entry.file) return drop()
      } catch (error) {
        // Refused for what it is now; anything else may be over next time.
        return error instanceof FileRefused ? drop() : false
      }
    }
    try {
      const out = await coderReadFile(host, absPath, { maxOutputBytes: EDITOR_FULL_READ_BUDGET })
      const facts = readFacts(out)
      // `file`: it was renamed, and its bytes are no longer shown by its name.
      if (entry.file || facts.readOnly !== entry.readOnly) return drop()
      return isCurrent() && refreshCleanEditorCacheEntry(entry, out.content ?? '', out.revision ?? undefined, facts)
    } catch (error) {
      return isTooLargeError(errorMessage(error)) ? drop() : false
    }
  }
}
