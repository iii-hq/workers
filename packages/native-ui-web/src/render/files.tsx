/** What the pieces that show a file of the worker share (catalogue 7): the picture as it comes, and the line when it can't. */

import { type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react'
import type { Json } from '../host/catalog'
import { asPng, canRetry, dataUrl, type FileUse, fileId, isFile, type ReadFile } from '../host/files'
import { Icon, useHost } from './core'

export type Size = [w: number, h: number]

/** An element's own size in px, whatever scale it is drawn at; [0, 0] where nothing measures (under jsdom). */
export function useBox(el: HTMLElement | null): Size {
  const [size, setSize] = useState<Size>([0, 0])
  useLayoutEffect(() => {
    if (!el) return
    const measure = () => {
      const { offsetWidth: w, offsetHeight: h } = el
      setSize((was) => (was[0] === w && was[1] === h ? was : [w, h]))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [el])
  return size
}

/** Where a pointer is in an element, and the element's size, in its own px: as {@link useBox}, whatever scale it is drawn at. */
export function pointIn(
  e: { clientX: number; clientY: number },
  el: Element,
): { x: number; y: number; w: number; h: number } {
  const r = el.getBoundingClientRect()
  const own = (el as HTMLElement).offsetWidth
  const scale = r.width && own ? r.width / own : 1
  return { x: (e.clientX - r.left) / scale, y: (e.clientY - r.top) / scale, w: r.width / scale, h: r.height / scale }
}

export interface Shown<T> {
  /** What came last: it stays until what the prop names now is there. */
  value: T | null
  /** Whether `value` is an earlier file's, with this one still to come. */
  stale: boolean
  error: { code: string; message: string } | null
  retry: () => void
}

/** The file a prop names, read as `use` and turned into what is drawn. Null when the prop has none. */
export function useFile<T>(file: Json, use: FileUse, turn: (read: ReadFile) => T | Promise<T>): Shown<T> {
  const host = useHost()
  const given = isFile(file) ? file : null
  const id = given ? fileId(given) : null
  const [tries, setTries] = useState(0)
  const [state, setState] = useState<{ id: string | null; value: T | null; error: Shown<T>['error'] }>({
    id: null,
    value: null,
    error: null,
  })
  // biome-ignore lint/correctness/useExhaustiveDependencies: a file is its id; `tries` asks again
  useEffect(() => {
    if (!given) {
      setState({ id: null, value: null, error: null })
      return
    }
    let gone = false
    host
      .readFile(given, use)
      .then(turn)
      .then(
        (value) => gone || setState({ id, value, error: null }),
        (err) => {
          const { code = 'invocation_failed', message = String(err) } = err as { code?: string; message?: string }
          if (!gone) setState({ id, value: null, error: { code, message } })
        },
      )
    return () => {
      gone = true
    }
  }, [host, id, use, tries])
  const retry = useCallback(() => setTries((n) => n + 1), [])
  return useMemo(
    () => ({
      value: id ? state.value : null,
      stale: state.id !== id,
      error: state.id === id ? state.error : null,
      retry,
    }),
    [state, id, retry],
  )
}

export const usePicture = (file: Json): Shown<string> => useFile(file, 'picture', dataUrl)

/** An Image's: a GIF is its first frame. */
export const useImage = (file: Json): Shown<string> => useFile(file, 'image', still)

async function still(read: ReadFile): Promise<string> {
  if (read.mime !== 'image/gif') return dataUrl(read)
  const png = await asPng(new Blob([read.bytes], { type: read.mime }))
  return dataUrl({ bytes: new Uint8Array(await png.arrayBuffer()), mime: png.type })
}

/** media.failure: a muted line in the box, with Try again where asking once more may help. */
export function Failure({ code, retry }: { code: string; retry: () => void }): ReactNode {
  return (
    <div className="nui-failure nui-t-small">
      <Icon name="circle-alert" size={14} />
      <span>Can't be shown here</span>
      {canRetry(code) ? (
        <button
          type="button"
          className="nui-failure-retry nui-t-smallStrong"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation()
            retry()
          }}
        >
          Try again
        </button>
      ) : null}
    </div>
  )
}
