import { useEffect, useRef, useState } from 'react'
import {
  type DiskPicture,
  diskPictureKey,
  loadDiskPicture,
  PictureChangedError,
} from '@/lib/attachments/disk-picture'

/** The picture as a `data:` URL once read, or that its file changed since. */
export interface DiskPictureState {
  dataUrl?: string
  changed?: boolean
}

const NONE: DiskPictureState = {}

/** Reads `picture` from disk; a file that is gone answers nothing. */
export function useDiskPicture(
  picture: DiskPicture | undefined,
): DiskPictureState {
  // By its key: a transcript read again brings the same call as a new object.
  const key = picture && diskPictureKey(picture)
  const latest = useRef(picture)
  latest.current = picture
  const [read, setRead] = useState<DiskPictureState & { key?: string }>(NONE)
  useEffect(() => {
    if (!key || !latest.current) return
    let current = true
    loadDiskPicture(latest.current).then(
      (dataUrl) => current && setRead({ key, dataUrl }),
      (error: unknown) =>
        current &&
        setRead({ key, changed: error instanceof PictureChangedError }),
    )
    return () => {
      current = false
    }
  }, [key])
  return key && read.key === key ? read : NONE
}
