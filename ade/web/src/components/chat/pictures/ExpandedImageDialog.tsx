/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 274cd86cac2), MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */
import { Dialog as BaseDialog } from '@base-ui/react/dialog'
import {
  ChevronLeft,
  ChevronRight,
  MessageSquarePlus,
  Pencil,
  X,
} from '@iii-workers/icons'
import { type RefObject, useRef, useState } from 'react'
import {
  Dialog,
  DialogOverlay,
  DialogPortal,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { PortalScope } from '@/lib/ui-scope'
import {
  type ExpandedImageItem,
  type ExpandedImagePreview,
  usePicture,
} from './ExpandedImagePreview'
import { MediaActions } from './MediaActions'
import { ZoomableImage, type ZoomableImageHandle } from './ZoomableImage'
import './pictures.css'

export function ExpandedImageDialog({
  preview,
  onClose,
}: {
  preview: ExpandedImagePreview
  onClose: () => void
}) {
  const [at, setAt] = useState(preview.index)
  const count = preview.images.length
  const index = Math.min(at, count - 1)
  const item = preview.images[index]
  const close = useRef<HTMLButtonElement>(null)
  const zoom = useRef<ZoomableImageHandle>(null)
  const [opener] = useState(() => document.activeElement)
  const empty = useRef(false)
  const menu = useRef(false)
  const step = (delta: number) => setAt((index + delta + count) % count)
  if (!item) return null
  return (
    <Dialog
      open
      onOpenChange={(open, details) => {
        if (open) return
        if (menu.current && details.reason === 'escape-key') {
          details.cancel()
          return
        }
        onClose()
      }}
    >
      <DialogPortal>
        <PortalScope>
          <DialogOverlay shade="picture" />
          <BaseDialog.Popup
            data-image-viewer-root=""
            data-image-zoom-exempt=""
            className="picture-popup fixed inset-0 z-50 m-auto flex h-[92dvh] w-[92vw] items-center justify-center outline-none"
            initialFocus={close}
            finalFocus={() =>
              opener instanceof HTMLElement && opener.isConnected
                ? opener
                : null
            }
            onKeyDown={(e) => {
              if (
                menu.current ||
                e.defaultPrevented ||
                e.altKey ||
                e.ctrlKey ||
                e.metaKey
              )
                return
              if (zoom.current?.pan(e.key)) e.preventDefault()
              else if (
                count > 1 &&
                (e.key === 'ArrowLeft' || e.key === 'ArrowRight')
              ) {
                e.preventDefault()
                step(e.key === 'ArrowLeft' ? -1 : 1)
              }
            }}
            onPointerDown={(e) => {
              empty.current = e.target === e.currentTarget
            }}
            onPointerUp={(e) => {
              if (e.target !== e.currentTarget) empty.current = false
            }}
            onClick={(e) => {
              if (empty.current && e.target === e.currentTarget) onClose()
              empty.current = false
            }}
          >
            <DialogTitle className="sr-only">
              Expanded image preview
            </DialogTitle>
            {count > 1 && (
              <span className="picture-navigation left-0">
                <IconButton
                  label="Previous picture"
                  surface="picture"
                  onClick={() => step(-1)}
                >
                  <ChevronLeft className="size-5" />
                </IconButton>
              </span>
            )}
            <Current
              key={item.attachment?.id ?? index}
              {...{ item, index, count, zoom, close, onClose, menu }}
            />
            {count > 1 && (
              <span className="picture-navigation right-0">
                <IconButton
                  label="Next picture"
                  surface="picture"
                  onClick={() => step(1)}
                >
                  <ChevronRight className="size-5" />
                </IconButton>
              </span>
            )}
          </BaseDialog.Popup>
        </PortalScope>
      </DialogPortal>
    </Dialog>
  )
}

function Current({
  item,
  index,
  count,
  zoom,
  close,
  onClose,
  menu,
}: {
  item: ExpandedImageItem
  index: number
  count: number
  zoom: RefObject<ZoomableImageHandle | null>
  close: RefObject<HTMLButtonElement | null>
  onClose: () => void
  menu: RefObject<boolean>
}) {
  const source = usePicture(item)
  const { name, src, draw, addToMessage } = source
  const [note, setNote] = useState<string>()
  const [broken, setBroken] = useState(false)
  return (
    <MediaActions
      source={
        source.openFile
          ? {
              ...source,
              openFile: () => {
                onClose()
                source.openFile?.()
              },
            }
          : source
      }
      onMenuChange={(open) => {
        menu.current = open
      }}
    >
      <div className="relative isolate z-10 flex max-h-full max-w-(--media-width) flex-col items-center text-picture-ink">
        <div className="mb-2 flex w-full min-w-[min(14rem,var(--media-width))] items-center gap-2 [contain:inline-size]">
          <span
            dir="auto"
            className="mr-auto truncate text-sm font-medium text-picture-ink/90"
            aria-live="polite"
          >
            {name}
            {count > 1 ? ` (${index + 1}/${count})` : ''}
          </span>
          {addToMessage && (
            <IconButton
              surface="picture"
              label="Add to message"
              onClick={() => setNote(addToMessage())}
              disabled={!src || broken}
            >
              <MessageSquarePlus />
            </IconButton>
          )}
          {draw && (
            <IconButton
              surface="picture"
              label="Draw on image"
              disabled={!src || broken}
              onClick={() => {
                onClose()
                draw()
              }}
            >
              <Pencil />
            </IconButton>
          )}
          <IconButton
            ref={close}
            surface="picture"
            label="Close"
            tooltip={false}
            onClick={onClose}
          >
            <X />
          </IconButton>
        </div>
        {source.failed || broken ? (
          <div
            role="alert"
            className="flex h-48 w-[min(var(--media-width),32rem)] flex-col items-center justify-center gap-3 rounded-lg border border-border/70 bg-picture-shade p-6 text-center text-sm shadow-2xl"
          >
            {source.failed ??
              'Image unavailable. The file may have been moved or deleted.'}
            {src && /^https?:/i.test(src) && (
              <a href={src} rel="noreferrer" target="_blank">
                Open original
              </a>
            )}
          </div>
        ) : src ? (
          <ZoomableImage
            ref={zoom}
            src={src}
            name={name}
            mimeType={item.mimeType}
            onError={() => setBroken(true)}
          />
        ) : (
          <span role="status" className="sr-only">
            Loading image
          </span>
        )}
        {note && (
          <span
            role="status"
            className="absolute bottom-2 rounded-lg bg-picture-shade/85 px-3 py-2 text-sm"
          >
            {note}
          </span>
        )}
      </div>
    </MediaActions>
  )
}
