import { useEffect, useState } from 'react'
import type { Size } from './marks'
import { loadImage, openFile } from './paint'

export interface OpenPicture extends Size {
  url: string
}

/** The picture with its size as it is seen; null until it is there, 'broken'
 * when the browser can't open it. */
export function usePicture(picture: Blob | string): OpenPicture | 'broken' | null {
  const [opened, setOpened] = useState<{ picture: Blob | string; as: OpenPicture | 'broken' } | null>(null)
  useEffect(() => {
    const url = typeof picture === 'string' ? picture : URL.createObjectURL(picture)
    let gone = false
    const opening = typeof picture === 'string' ? loadImage(url) : openFile(picture, url)
    opening.then(
      (image) => {
        if (!gone) setOpened({ picture, as: { url, width: image.naturalWidth, height: image.naturalHeight } })
      },
      () => {
        if (!gone) setOpened({ picture, as: 'broken' })
      },
    )
    return () => {
      gone = true
      if (typeof picture !== 'string') URL.revokeObjectURL(url)
    }
  }, [picture])
  return opened?.picture === picture ? opened.as : null
}
