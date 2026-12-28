import { errorMessage } from '@iii-dev/console-ui/format'
import { Download } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { ImageViewer, ImageViewerAction } from '@/components/ui/ImageViewer'
import { loadAttachment } from '@/lib/attachments/attachment-cache'
import { base64ToBlob } from '@/lib/attachments/store'
import { formatSize, isViewable } from '@/lib/attachments/viewable'
import { saveBlob } from '@/lib/save-blob'
import type { Attachment } from '@/types/chat'

type Picture = { of: Attachment; src?: string; failed?: string }

/** The attachment's bytes as the viewer takes them, read while it is shown. */
function usePicture(
  attachment: Attachment,
  sessionId: string | undefined,
  open: boolean,
): Partial<Picture> {
  const [picture, setPicture] = useState<Picture>()
  useEffect(() => {
    if (!open || attachment.dataUrl) return
    if (attachment.file) {
      const src = URL.createObjectURL(attachment.file)
      setPicture({ of: attachment, src })
      return () => {
        URL.revokeObjectURL(src)
        setPicture(undefined)
      }
    }
    if (!sessionId || !attachment.attachmentId) return
    let shown = true
    loadAttachment(sessionId, attachment.attachmentId).then(
      ({ dataUrl }) => {
        if (shown) setPicture({ of: attachment, src: dataUrl })
      },
      (cause: unknown) => {
        if (shown)
          setPicture({
            of: attachment,
            failed: `could not load the picture: ${errorMessage(cause)}`,
          })
      },
    )
    return () => {
      shown = false
    }
  }, [attachment, sessionId, open])
  if (attachment.dataUrl) return { src: attachment.dataUrl }
  return picture?.of === attachment ? picture : {}
}

function save({ file, name, type }: Attachment, src: string): void {
  saveBlob(file ?? base64ToBlob(src.slice(src.indexOf(',') + 1), type), name)
}

/** The pictures attached to a message, in the viewer, one after the other. */
export function AttachmentViewer({
  pictures: attachments,
  first,
  sessionId,
  open,
  onOpenChange,
}: {
  pictures: readonly Attachment[]
  /** The one that was clicked. */
  first: Attachment
  sessionId?: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [at, setAt] = useState<string>()
  const pictures = attachments.filter((one) => isViewable(one, sessionId))
  const index = Math.max(
    0,
    pictures.findIndex(({ id }) => id === (at ?? first.id)),
  )
  const current = pictures[index] ?? first
  const { src, failed } = usePicture(current, sessionId, open)
  return (
    <ImageViewer
      open={open}
      onOpenChange={(next) => {
        if (!next) setAt(undefined)
        onOpenChange(next)
      }}
      src={src}
      loading={!failed}
      unavailableReason={failed}
      alt={current.name}
      title={current.name}
      description={`${current.type.replace('image/', '')} · ${formatSize(current.size)}`}
      actions={
        <ImageViewerAction
          label="Download"
          disabled={!src}
          onClick={() => {
            if (src) save(current, src)
          }}
        >
          <Download aria-hidden />
        </ImageViewerAction>
      }
      steps={{
        index,
        count: pictures.length,
        onStep: (next) => setAt(pictures[next].id),
      }}
    />
  )
}
