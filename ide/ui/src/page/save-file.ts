/* Saving a file of the browsed folder to the computer the browser runs on.
   The worker may run elsewhere, so the bytes travel over the engine in
   chunks and become a download once they are all here. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { readFileBytes } from './file-bytes'
import { readErrorMessage } from './load-error'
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

/** `name` is the file's, with its place when there are several. `total` is 0
    until the worker has said how large it is. */
export type SaveState =
  | { name: string; phase: 'reading'; received: number; total: number }
  | { name: string; phase: 'failed'; message: string }

/** Reads and saves files one after the other. The next
    call takes the place of what is still being read. A small file is there
    before there is anything to say about it. */
export function useSaveFile(
  host: Host,
  deliver: (name: string, blob: Blob) => void = downloadBlob,
): { state: SaveState | null; save: (absPaths: readonly string[]) => void; dismiss: () => void } {
  const [state, setState] = useState<SaveState | null>(null)
  const currentRef = useRef<AbortController | null>(null)
  const dismiss = useCallback(() => {
    currentRef.current?.abort()
    currentRef.current = null
    setState(null)
  }, [])
  useEffect(
    () => () => {
      currentRef.current?.abort()
      currentRef.current = null
    },
    [],
  )
  const save = useCallback(
    async (absPaths: readonly string[]) => {
      dismiss()
      const controller = new AbortController()
      currentRef.current = controller
      const mine = () => currentRef.current === controller
      const several = absPaths.length > 1
      const failed: { name: string; message: string }[] = []
      for (const [index, absPath] of absPaths.entries()) {
        const name = basename(absPath)
        const shown = several ? `${name} (${index + 1} of ${absPaths.length})` : name
        if (several) setState({ name: shown, phase: 'reading', received: 0, total: 0 })
        try {
          const { blob } = await readFileBytes(host, absPath, 'application/octet-stream', {
            maxBytes: SAVE_MAX_BYTES,
            signal: controller.signal,
            onProgress: (received, total) => {
              if (mine() && received < total) setState({ name: shown, phase: 'reading', received, total })
            },
          })
          if (!mine()) return
          deliver(name, blob)
        } catch (error) {
          if (!mine()) return
          // With its folder: several often share a name.
          const label = several ? absPath.split('/').slice(-2).join('/') : name
          failed.push({ name: label, message: readErrorMessage(errorMessage(error)) })
        }
      }
      dismiss()
      if (failed.length === 0) return
      setState({
        phase: 'failed',
        ...(several
          ? {
              name: `${failed.length} of ${absPaths.length} files`,
              message: failed.map(({ name, message }) => `${name}: ${message}`).join('; '),
            }
          : failed[0]),
      })
    },
    [host, deliver, dismiss],
  )
  return { state, save, dismiss }
}
