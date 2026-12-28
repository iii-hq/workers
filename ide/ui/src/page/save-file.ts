/* Saving a file of the browsed folder to the computer the browser runs on.
   The worker may run elsewhere, so the bytes travel over the engine in
   chunks and become a download once they are all here. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type FileBytes, readFileBytes } from './file-bytes'
import { basename } from './paths'

/** The page holds the whole file until the browser has it. */
export const SAVE_MAX_BYTES = 512 * 1024 * 1024

/** Hands `blob` to the browser as a download. */
export function downloadBlob(name: string, blob: Blob): void {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  // Some browsers read the blob after click() returns: free it later.
  setTimeout(() => URL.revokeObjectURL(url), 30_000)
}

export type SaveState =
  | { name: string; phase: 'reading'; received: number; total: number }
  | { name: string; phase: 'failed'; message: string }

/** One download at a time: the next one takes the place of one still being
    read. A small file is there before there is anything to say about it. */
export function useSaveFile(
  host: Host,
  deliver: (name: string, blob: Blob) => void = downloadBlob,
): { state: SaveState | null; save: (absPath: string) => void; dismiss: () => void } {
  const [state, setState] = useState<SaveState | null>(null)
  const currentRef = useRef<AbortController | null>(null)
  const dismiss = useCallback(() => {
    currentRef.current?.abort()
    currentRef.current = null
    setState(null)
  }, [])
  useEffect(() => () => currentRef.current?.abort(), [])
  const save = useCallback(
    (absPath: string) => {
      dismiss()
      const controller = new AbortController()
      currentRef.current = controller
      const name = basename(absPath)
      const mine = () => currentRef.current === controller
      const done = (bytes: FileBytes) => {
        if (!mine()) return
        dismiss()
        deliver(name, bytes.blob)
      }
      readFileBytes(host, absPath, 'application/octet-stream', {
        maxBytes: SAVE_MAX_BYTES,
        signal: controller.signal,
        onProgress: (received, total) => {
          if (mine() && received < total) setState({ name, phase: 'reading', received, total })
        },
      }).then(done, (error: unknown) => {
        if (mine()) setState({ name, phase: 'failed', message: errorMessage(error) })
      })
    },
    [host, deliver, dismiss],
  )
  return { state, save, dismiss }
}
