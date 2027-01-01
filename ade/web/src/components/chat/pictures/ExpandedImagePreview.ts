/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 274cd86cac2), MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */
import { useEffect, useState } from 'react'
import { loadAttachment } from '@/lib/attachments/attachment-cache'
import { errText } from '@/lib/errors'
import type { FileLinkPlace } from '@/lib/file-navigation'
import type { Attachment } from '@/types/chat'
import { imageZoomTarget } from '../image-zoom-target'

export type ExpandedImageItem = {
  name: string
  src?: string
  mimeType?: string
  blob?: Blob
  attachment?: Attachment
  sessionId?: string
  failed?: string
  place?: FileLinkPlace
  openFile?: () => void
  addToMessage?: () => string | undefined
  draw?: () => void
}
export type ExpandedImagePreview = {
  images: ExpandedImageItem[]
  index: number
}

// Only pictures already shown belong here. In particular, a remote URL on
// a "Show picture" button must never become a request through the arrows.
export function galleryAt(
  target: EventTarget | null,
): ExpandedImagePreview | null {
  if (!(target instanceof HTMLImageElement) || !imageZoomTarget(target))
    return null
  const group = target.closest('[data-function-call-group]')
  const scope = group ?? target.closest('[data-message-row], article')
  const nodes = scope
    ? [...scope.querySelectorAll('img')].filter(
        (node) =>
          !node.closest('[inert], [data-repeated-picture]') &&
          imageZoomTarget(node),
      )
    : [target]
  const index = nodes.indexOf(target)
  if (index < 0) return null
  return {
    index,
    images: nodes.map((node) => ({
      src: node.currentSrc || node.src,
      name: node.alt || 'Image',
    })),
  }
}

export function usePicture(item: ExpandedImageItem) {
  const { attachment, sessionId } = item
  const file = attachment?.file
  const id = attachment?.attachmentId
  const src = item.src ?? attachment?.dataUrl
  const [loaded, setLoaded] = useState<{ src?: string; failed?: string }>({})
  useEffect(() => {
    if (src) return
    if (file) {
      const url = URL.createObjectURL(file)
      setLoaded({ src: url })
      return () => URL.revokeObjectURL(url)
    }
    if (!id || !sessionId) return
    let shown = true
    loadAttachment(sessionId, id).then(
      ({ dataUrl }) => {
        if (shown) setLoaded({ src: dataUrl })
      },
      (cause) => {
        if (shown)
          setLoaded({
            failed: `could not load the picture: ${errText(cause)}`,
          })
      },
    )
    return () => {
      shown = false
    }
  }, [src, file, id, sessionId])
  return {
    ...item,
    src: src ?? loaded.src,
    failed: item.failed ?? loaded.failed,
    blob: item.blob ?? file,
  }
}
