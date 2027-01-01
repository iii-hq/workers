import {
  Blocks,
  File,
  Image as ImageIcon,
  Loader2,
  TriangleAlert,
} from '@iii-workers/icons'
import {
  ImageThumbnailButton,
  ImageViewer,
  useImageViewer,
} from '@/components/ui/ImageViewer'
import { useLazyAttachment } from '@/hooks/use-lazy-attachment'
import { formatBytes } from '@/lib/attachments/shared'
import { slashCommandLabel } from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'
import { DownloadButton, isLazyImage, useImageSource } from './AttachmentChip'
import { pictureName } from './PlacedChips'

interface SentProps {
  attachment: Attachment
  sessionId?: string
  /** The send is still storing this file. */
  uploading?: boolean
}

/**
 * What a person sent with a message and did not place in its words, under the
 * bubble: pictures as small squares that open full screen, any other file as
 * a card with its name, its size and its download.
 */
export function SentAttachments({
  attachments,
  sessionId,
  pendingIds,
}: {
  attachments: readonly Attachment[]
  sessionId?: string
  pendingIds?: readonly string[]
}) {
  return (
    <div
      data-user-attachments=""
      className="flex max-w-full min-w-0 flex-wrap justify-end gap-2"
    >
      {attachments.map((attachment) => {
        const Part = isPicture(attachment, sessionId) ? SentPicture : SentFile
        return (
          <Part
            key={attachment.id}
            attachment={attachment}
            sessionId={sessionId}
            uploading={pendingIds?.includes(attachment.id)}
          />
        )
      })}
    </div>
  )
}

function isPicture(attachment: Attachment, sessionId?: string): boolean {
  return (
    attachment.type.startsWith('image/') &&
    (attachment.dataUrl !== undefined ||
      attachment.file !== undefined ||
      isLazyImage(attachment, sessionId))
  )
}

function SentPicture({ attachment, sessionId, uploading }: SentProps) {
  const lazy = isLazyImage(attachment, sessionId)
  const stored = useLazyAttachment(sessionId, attachment.attachmentId, lazy)
  const viewer = useImageViewer()
  const src =
    useImageSource(attachment, true) ??
    (stored.state.phase === 'ready' ? stored.state.dataUrl : undefined)
  const failed = lazy && stored.state.phase === 'failed'
  const name = pictureName(attachment.name)
  return (
    <span
      ref={lazy ? stored.ref : undefined}
      className={cn('flex', uploading && 'upload-shine')}
      {...(lazy ? { 'data-lazy-image': stored.state.phase } : {})}
      {...(uploading ? { 'data-uploading': '', 'aria-busy': true } : {})}
    >
      <ImageThumbnailButton
        title={name}
        // Without its bytes a tap asks for them, or asks again.
        onClick={() => (src ? viewer.show() : stored.request())}
      >
        <span className="flex size-19 items-center justify-center overflow-hidden rounded-lg border border-edge bg-card">
          {src ? (
            <img src={src} alt="" className="size-full object-cover" />
          ) : failed ? (
            <TriangleAlert aria-hidden className="size-5 text-warn" />
          ) : lazy && stored.state.phase === 'loading' ? (
            <Loader2
              aria-hidden
              className="size-5 animate-spin text-ink-ghost"
            />
          ) : (
            <ImageIcon aria-hidden className="size-5 text-ink-faint" />
          )}
        </span>
      </ImageThumbnailButton>
      <ImageViewer
        open={viewer.open}
        onOpenChange={viewer.setOpen}
        src={src}
        alt={name}
        title={name}
        description={[
          attachment.type.replace('image/', ''),
          // A stored picture's size is not in the message.
          ...(attachment.size > 0 ? [formatBytes(attachment.size)] : []),
        ].join(' · ')}
        unavailableReason={
          stored.state.phase === 'failed'
            ? `Could not load the picture: ${stored.state.reason}`
            : undefined
        }
      />
    </span>
  )
}

function SentFile({ attachment, sessionId, uploading }: SentProps) {
  const skill = attachment.type === 'text/x-skill'
  const Icon = skill
    ? Blocks
    : attachment.type.startsWith('image/')
      ? ImageIcon
      : File
  const name = skill
    ? `/${slashCommandLabel(attachment.name)}`
    : pictureName(attachment.name)
  return (
    <span
      className={cn(
        'flex h-13 max-w-full min-w-0 items-center gap-3 rounded-lg border border-edge bg-card pr-3.5 pl-3 font-inter',
        uploading && 'upload-shine',
      )}
      {...(uploading ? { 'data-uploading': '', 'aria-busy': true } : {})}
    >
      <Icon aria-hidden className="size-5 shrink-0 text-ink-faint" />
      <span className="flex min-w-0 flex-col">
        <span
          className="truncate text-sm font-medium text-ink"
          title={attachment.name}
        >
          {name}
        </span>
        <span className="text-body text-ink-faint tabular-nums">
          {formatBytes(attachment.size)}
        </span>
      </span>
      {uploading ? (
        <Loader2
          aria-hidden
          className="ml-1 size-4 shrink-0 animate-spin text-ink-faint"
        />
      ) : sessionId && attachment.attachmentId ? (
        <DownloadButton
          sessionId={sessionId}
          attachmentId={attachment.attachmentId}
          name={name}
          className="-mr-3 flex size-control-touch items-center justify-center"
        />
      ) : null}
    </span>
  )
}
