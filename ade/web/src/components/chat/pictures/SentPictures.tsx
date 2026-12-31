/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 274cd86cac2), MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */
import { type CSSProperties, useEffect, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { useLazyAttachment } from '@/hooks/use-lazy-attachment'
import { isLazyImage } from '@/lib/attachments/viewable'
import { saveBlob } from '@/lib/save-blob'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'
import { downloadStoredAttachment } from '../AttachmentChip'
import { AttachmentViewer } from '../AttachmentViewer'

const edge =
  'relative after:pointer-events-none after:absolute after:inset-0 after:z-10 picture-edge after:ring-1 after:ring-inset after:ring-picture-shade/9 dark:after:ring-picture-ink/12'

export function SentPictures({
  pictures,
  sessionId,
  pendingIds,
  aboveText,
}: {
  pictures: Attachment[]
  sessionId?: string
  pendingIds?: readonly string[]
  aboveText: boolean
}) {
  const [first, setFirst] = useState<Attachment>()
  const count = pictures.length
  return (
    <div className="flex max-w-[80%] justify-end">
      <div
        data-sent-pictures=""
        className={cn(
          'grid max-w-full',
          count > 1 && [
            edge,
            'w-80 gap-px overflow-hidden rounded-2xl bg-picture-shade/9 dark:bg-picture-ink/12',
            aboveText && 'rounded-br-md',
            count === 2
              ? 'auto-rows-[12rem] grid-cols-2'
              : count === 3
                ? 'auto-rows-[calc(6rem-0.5px)] grid-cols-[3fr_2fr]'
                : 'auto-rows-[6rem] grid-cols-2',
          ],
        )}
      >
        {pictures.map((picture, index) => (
          <Tile
            key={picture.id}
            picture={picture}
            sessionId={sessionId}
            uploading={pendingIds?.includes(picture.id)}
            lone={count === 1}
            onPreview={() => setFirst(picture)}
            className={cn(
              count === 1
                ? [edge, 'rounded-2xl', aboveText && 'rounded-br-md']
                : 'bg-background',
              count === 3 && index === 0 && 'row-span-2',
              count > 3 &&
                count % 2 === 1 &&
                index === count - 1 &&
                'col-span-2',
            )}
          />
        ))}
      </div>
      {first && (
        <AttachmentViewer
          open
          pictures={pictures}
          first={first}
          sessionId={sessionId}
          onOpenChange={(open) => {
            if (!open) setFirst(undefined)
          }}
        />
      )}
    </div>
  )
}

function Tile({
  picture,
  sessionId,
  uploading,
  lone,
  onPreview,
  className,
}: {
  picture: Attachment
  sessionId?: string
  uploading?: boolean
  lone: boolean
  onPreview: () => void
  className: string
}) {
  const lazy = isLazyImage(picture, sessionId)
  const stored = useLazyAttachment(sessionId, picture.attachmentId, lazy)
  const { file, dataUrl, name } = picture
  const [local, setLocal] = useState<string>()
  useEffect(() => {
    if (dataUrl || !file) return
    const url = URL.createObjectURL(file)
    setLocal(url)
    return () => URL.revokeObjectURL(url)
  }, [dataUrl, file])
  const src =
    dataUrl ??
    (file ? local : undefined) ??
    (stored.state.phase === 'ready' ? stored.state.dataUrl : undefined)
  const [broken, setBroken] = useState<string>()
  const [lost, setLost] = useState(false)
  const [frame, setFrame] = useState<{
    width: number
    height: number
    minimum: number
  }>()
  const ready = src && broken !== src
  const retry = stored.state.phase === 'failed' && stored.state.retryable
  // Not every picture is one a browser can show: the original is still there.
  const id = picture.attachmentId
  const download =
    broken && broken === src
      ? file
        ? () => saveBlob(file, name)
        : sessionId && id
          ? () => {
              downloadStoredAttachment(sessionId, id, name).catch(() =>
                setLost(true),
              )
            }
          : undefined
      : undefined
  return (
    <div
      ref={lazy ? stored.ref : undefined}
      className={cn(
        'min-w-0 overflow-hidden bg-background/70',
        className,
        uploading && 'upload-shine',
      )}
      aria-busy={uploading}
      data-uploading={uploading ? '' : undefined}
    >
      <Pressable
        className={cn('block size-full', !download && 'cursor-zoom-in')}
        aria-label={
          download
            ? `Download ${name}`
            : retry
              ? `Retry ${name}`
              : `Preview ${name}`
        }
        onClick={() => {
          if (ready) onPreview()
          else if (download) {
            setLost(false)
            download()
          } else stored.request()
        }}
      >
        {ready ? (
          <img
            src={src}
            loading="lazy"
            decoding="async"
            alt={name}
            className={cn(
              'block transform-gpu',
              lone
                ? [
                    'max-w-full object-contain',
                    frame
                      ? 'h-auto w-(--frame-width) min-h-(--frame-min) aspect-(--frame-ratio)'
                      : 'h-48 w-auto min-w-24',
                  ]
                : 'size-full object-cover',
            )}
            style={
              {
                '--frame-width': frame && `${frame.width}px`,
                '--frame-min': frame && `${frame.minimum}px`,
                '--frame-ratio': frame && `${frame.width}/${frame.height}`,
              } as CSSProperties
            }
            onError={() => setBroken(src)}
            onLoad={({ currentTarget: image }) => {
              if (!lone || !image.naturalHeight) return
              const height = Math.min(image.naturalHeight, 192)
              const width = Math.max(
                (height * image.naturalWidth) / image.naturalHeight,
                Math.min(24, image.naturalWidth),
              )
              setFrame({
                width,
                height,
                minimum: Math.min(24, image.naturalHeight),
              })
            }}
          />
        ) : (
          <span
            className={cn(
              'flex min-h-18 items-center justify-center px-2 py-3 text-center text-xs break-all text-muted-foreground/70',
              lone ? 'h-48 w-64 max-w-full' : 'h-full',
            )}
          >
            {name}
            {download
              ? lost
                ? ' · Could not download'
                : ' · Download'
              : retry
                ? ' · Retry'
                : ''}
          </span>
        )}
      </Pressable>
    </div>
  )
}
