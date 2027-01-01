/**
 * A picture as small as its chip shows it. A picked file over the preview limit
 * (`from-files.ts`) has no data URL, and the whole picture would be a lot to
 * keep decoded for one line of text. Made once per file, from its own bytes.
 */

import { useEffect, useState } from 'react'

/** Twice the composer's square, for a dense screen. */
const EDGE = 112

const made = new WeakMap<File, Promise<string | undefined>>()

async function make(file: File): Promise<string | undefined> {
  let bitmap = await createImageBitmap(file, { resizeHeight: EDGE })
  if (bitmap.width < EDGE) {
    bitmap.close()
    bitmap = await createImageBitmap(file, { resizeWidth: EDGE })
  }
  const canvas = document.createElement('canvas')
  canvas.width = EDGE
  canvas.height = EDGE
  // The middle of it, as `object-cover` cuts the others.
  canvas
    .getContext('2d')
    ?.drawImage(bitmap, (EDGE - bitmap.width) / 2, (EDGE - bitmap.height) / 2)
  bitmap.close()
  return canvas.toDataURL('image/png')
}

/** `undefined` for a file the browser can't draw. */
export function smallPicture(file: File): Promise<string | undefined> {
  const known = made.get(file)
  if (known) return known
  const picture = make(file).catch(() => undefined)
  made.set(file, picture)
  return picture
}

export function useSmallPicture(file: File | undefined): string | undefined {
  const [small, setSmall] = useState<{ file: File; src?: string }>()
  useEffect(() => {
    if (!file) return
    let gone = false
    void smallPicture(file).then((src) => {
      if (!gone) setSmall({ file, src })
    })
    return () => {
      gone = true
    }
  }, [file])
  return small?.file === file ? small?.src : undefined
}
