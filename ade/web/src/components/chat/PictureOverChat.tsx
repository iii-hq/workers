import { errorMessage } from '@iii-dev/console-ui/format'
import { Download, FolderOpen } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { ImageViewer } from '@/components/ui/ImageViewer'
import type { FileMentionRef } from '@/lib/file-mention-token'
import { useFileLinkActions } from '@/lib/file-navigation'
import { pictureType } from '@/lib/picture-type'
import { saveBlob } from '@/lib/save-blob'

type Loaded = { blob: Blob; src: string } | { failed: string }

/**
 * A picture on the machine iii runs on, in the ADE's viewer over the chat.
 * It is read when it opens, so it is always the version on the disk.
 */
export function PictureOverChat({
  reference,
  onClose,
  onShowInIde,
}: {
  reference: FileMentionRef
  onClose: () => void
  onShowInIde?: () => void
}) {
  const actions = useFileLinkActions()
  const [loaded, setLoaded] = useState<Loaded>()
  const latest = useRef({ actions, reference, onClose })
  useEffect(() => {
    const { actions, reference, onClose } = latest.current
    const leaving = new AbortController()
    let src: string | undefined
    actions
      ?.picture(reference, pictureType(reference.path) ?? '', {
        signal: leaving.signal,
      })
      .then(
        (blob) => {
          if (leaving.signal.aborted) return
          if (!blob) return onClose()
          src = URL.createObjectURL(blob)
          setLoaded({ blob, src })
        },
        (cause: unknown) => {
          if (!leaving.signal.aborted)
            setLoaded({ failed: errorMessage(cause) })
        },
      )
    return () => {
      leaving.abort()
      if (src) URL.revokeObjectURL(src)
    }
  }, [])

  const name = reference.path.slice(reference.path.lastIndexOf('/') + 1)
  const ready = loaded && 'src' in loaded ? loaded : null
  return (
    <ImageViewer
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      src={ready?.src}
      alt={name}
      title={name}
      loading={!loaded}
      unavailableReason={
        loaded && 'failed' in loaded ? loaded.failed : undefined
      }
      actions={
        <>
          <IconButton
            label="Download"
            disabled={!ready}
            onClick={() => {
              if (ready) saveBlob(ready.blob, name)
            }}
            className="size-11 sm:size-[30px]"
          >
            <Download aria-hidden />
          </IconButton>
          {onShowInIde ? (
            <IconButton
              label="Show in IDE"
              onClick={() => {
                onClose()
                onShowInIde()
              }}
              className="size-11 sm:size-[30px]"
            >
              <FolderOpen aria-hidden />
            </IconButton>
          ) : null}
        </>
      }
    />
  )
}
