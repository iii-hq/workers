import { Image as ImageIcon, X } from '@iii-workers/icons'
import { useState } from 'react'
import {
  ImageThumbnailButton,
  ImageViewer,
  useImageViewer,
} from '@/components/ui/ImageViewer'
import { Pressable } from '@/components/ui/Pressable'
import { formatBytes } from '@/lib/attachments/shared'
import { useSmallPicture } from '@/lib/attachments/small-picture'
import type { Attachment } from '@/types/chat'
import { chipIcon, chipName, useImageSource } from './AttachmentChip'
import { FileNameLabel } from './FileNameLabel'

interface ItemProps {
  attachment: Attachment
  onRemove: (id: string) => void
}

/**
 * What goes out with the draft, above its words: pictures as squares, files
 * with their name and size, each with its ×. The words keep a small chip where
 * each one was added; taking it out of either place takes it out of both.
 */
export function ComposerAttachments({
  attachments,
  onRemove,
}: {
  attachments: readonly Attachment[]
  onRemove: (id: string) => void
}) {
  if (attachments.length === 0) return null
  return (
    <ul
      aria-label="Attachments"
      className="composer-attachments flex gap-3 overflow-x-auto overscroll-x-contain px-3.5 pt-3.5 pb-0.5"
    >
      {attachments.map((attachment) => {
        const Item = attachment.type.startsWith('image/') ? Photo : FileCard
        return (
          <li key={attachment.id} className="flex shrink-0">
            <Item attachment={attachment} onRemove={onRemove} />
          </li>
        )
      })}
    </ul>
  )
}

function Photo({ attachment, onRemove }: ItemProps) {
  const { name } = attachment
  const viewer = useImageViewer()
  const drawn = useSmallPicture(
    attachment.dataUrl ? undefined : attachment.file,
  )
  const small = attachment.dataUrl ?? drawn
  const [broken, setBroken] = useState<string>()
  const src = useImageSource(attachment, viewer.open)
  return (
    <span className="relative flex">
      <ImageThumbnailButton
        title={name}
        onClick={viewer.show}
        className="size-14"
      >
        {small && small !== broken ? (
          <img
            src={small}
            alt=""
            draggable={false}
            onError={() => setBroken(small)}
            className="size-full rounded-lg object-cover outline -outline-offset-1 outline-foreground/15"
          />
        ) : (
          <span className="flex size-full items-center justify-center rounded-lg bg-popover text-ink-faint ring-1 ring-edge ring-inset">
            <ImageIcon aria-hidden className="size-5" />
          </span>
        )}
      </ImageThumbnailButton>
      <RemoveButton
        name={name}
        onClick={() => onRemove(attachment.id)}
        className="-top-4.5 -right-4.5 absolute size-control-touch"
        faceClassName="flex size-5.5 items-center justify-center rounded-full border border-input bg-popover text-ink group-hover/remove:bg-surface-hover"
        iconClassName="size-4"
      />
      <ImageViewer
        open={viewer.open}
        onOpenChange={viewer.setOpen}
        src={src}
        alt={name}
        title={name}
        description={`${attachment.type.replace('image/', '')} · ${formatBytes(attachment.size)}`}
      />
    </span>
  )
}

function FileCard({ attachment, onRemove }: ItemProps) {
  const Icon = chipIcon(attachment.type)
  return (
    <span className="composer-file-card flex min-w-0 items-center border border-edge bg-popover font-inter text-sm text-ink">
      <span
        aria-hidden
        className="composer-file-tile flex shrink-0 items-center justify-center rounded-md text-ink-faint"
      >
        <Icon className="size-4.25" />
      </span>
      <span className="composer-file-words flex min-w-0 flex-1">
        <FileNameLabel name={chipName(attachment)} className="leading-5" />
        <span className="shrink-0 text-xs leading-4 text-ink-faint tabular-nums">
          {formatBytes(attachment.size)}
        </span>
      </span>
      <RemoveButton
        name={attachment.name}
        onClick={() => onRemove(attachment.id)}
        className="size-control-lg pointer-coarse:size-control-touch"
        iconClassName="size-4"
      />
    </span>
  )
}

function RemoveButton({
  name,
  onClick,
  className,
  faceClassName = 'flex',
  iconClassName,
}: {
  name: string
  onClick: () => void
  className: string
  faceClassName?: string
  iconClassName: string
}) {
  return (
    <Pressable
      aria-label={`remove ${name}`}
      // The caret stays in the words, and a phone's keyboard stays up.
      onPointerDown={(event) => event.preventDefault()}
      onClick={onClick}
      className={`group/remove flex shrink-0 items-center justify-center rounded-md text-ink-faint hover:text-ink ${className}`}
    >
      <span className={faceClassName}>
        <X aria-hidden className={iconClassName} />
      </span>
    </Pressable>
  )
}
