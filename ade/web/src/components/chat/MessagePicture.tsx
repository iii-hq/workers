/**
 * The pictures of a reply and of a tool's result (an ACP agent's `image`
 * blocks; chat-media-composer §1.6). Each is drawn inline from the block's
 * bytes, or, when the transcript read left them out, fetched by its
 * `attachment_id` once it scrolls into view, through the same cache as a
 * person's picture chip. A click opens it in the transcript's image viewer:
 * MessageList opens any content-sized `<img>` that is not inside a control
 * (`imageZoomTarget`), so the picture is never wrapped in a button. It is
 * focusable itself, so Enter or Space on it opens the viewer the same way.
 */

import { Loader2, TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { useLazyAttachment } from '@/hooks/use-lazy-attachment'
import {
  imageBlockAttachment,
  isDrawableImage,
} from '@/lib/sessions/entry-mapper'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'
import { isLazyImage } from './AttachmentChip'

/** `reply`: the column's width, at most 320 px tall. `thumbnail`: a tool
    result in a folded group, 160 px high. Open details allow 256 px. */
type PictureSize = 'reply' | 'thumbnail' | 'detail'

const IMAGE_CLASS: Record<PictureSize, string> = {
  reply: 'max-h-80 max-w-full rounded-lg',
  thumbnail: 'max-h-40 max-w-full rounded-md',
  detail: 'max-h-64 max-w-full rounded-md',
}

/** The box a picture takes while its bytes load, or when they can't. */
const BOX_CLASS: Record<PictureSize, string> = {
  reply: 'h-40 w-64 max-w-full rounded-lg',
  thumbnail: 'size-40 rounded-md',
  detail: 'size-64 max-w-full rounded-md',
}

export function MessagePicture({
  picture,
  sessionId,
  size = 'reply',
}: {
  picture: Attachment
  sessionId?: string
  size?: PictureSize
}) {
  // An agent's picture of another type (an SVG, say) is never drawn, nor
  // fetched to be.
  const drawable = isDrawableImage(picture.type)
  const lazy = drawable && isLazyImage(picture, sessionId)
  const stored = useLazyAttachment(sessionId, picture.attachmentId, lazy)
  const src = !drawable
    ? undefined
    : (picture.dataUrl ??
      (stored.state.phase === 'ready' ? stored.state.dataUrl : undefined))
  // Bytes the browser can't decode (a PNG cut short, say): the source that
  // failed, so a new one is tried again.
  const [undecodable, setUndecodable] = useState<string>()
  const broken = src !== undefined && src === undecodable
  const phase =
    src && !broken
      ? 'ready'
      : broken || !lazy || stored.state.phase === 'failed'
        ? 'failed'
        : 'loading'
  const retry =
    !broken && stored.state.phase === 'failed' && stored.state.retryable
      ? stored.request
      : undefined
  return (
    <figure
      ref={lazy ? stored.ref : undefined}
      className="m-0 flex min-w-0 max-w-full"
      data-message-picture={phase}
    >
      {phase === 'ready' ? (
        <img
          src={src}
          alt={picture.name}
          // The viewer opens it whatever its drawn size (a wide, short
          // thumbnail is under imageZoomTarget's icon size).
          data-image-zoom=""
          onError={() => setUndecodable(src)}
          // biome-ignore lint/a11y/noNoninteractiveTabindex: MessageList opens the focused picture in the viewer with Enter or Space; a wrapping button would hide it from imageZoomTarget
          tabIndex={0}
          className={cn(
            'block h-auto w-auto cursor-zoom-in object-contain outline -outline-offset-1 outline-edge focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
            IMAGE_CLASS[size],
          )}
        />
      ) : phase === 'failed' ? (
        // A group, not an image: an image's children are hidden from a
        // screen reader, and Retry must stay reachable.
        // biome-ignore lint/a11y/useSemanticElements: a picture's failure box, not a form fieldset
        <div
          role="group"
          aria-label={`${picture.name}: can't load this image`}
          className={cn(
            'flex flex-col items-center justify-center gap-1.5 bg-surface px-3 text-center font-sans text-meta text-ink-faint',
            BOX_CLASS[size],
          )}
        >
          <TriangleAlert aria-hidden className="size-4 text-warn" />
          <span>Can't load this image</span>
          {retry ? (
            <Button variant="secondary" size="sm" onClick={retry}>
              Retry
            </Button>
          ) : null}
        </div>
      ) : (
        <div
          role="img"
          aria-label={`${picture.name}: loading`}
          aria-busy="true"
          className={cn(
            'flex items-center justify-center bg-surface',
            BOX_CLASS[size],
          )}
        >
          <Loader2 aria-hidden className="size-4 animate-spin text-ink-ghost" />
        </div>
      )}
    </figure>
  )
}

/** A reply segment's pictures, one under the other, under its prose. */
export function ReplyPictures({
  pictures,
  sessionId,
}: {
  pictures: Attachment[]
  sessionId?: string
}) {
  return (
    <div data-reply-pictures="" className="flex min-w-0 flex-col gap-2">
      {pictures.map((picture) => (
        <MessagePicture
          key={picture.id}
          picture={picture}
          sessionId={sessionId}
        />
      ))}
    </div>
  )
}

/** The content blocks of a settled call's result: `functionResultOutput`'s
    `{content, details}`, or a failed call's `{error: {content}}`. */
function resultContent(output: unknown): unknown {
  if (!output || typeof output !== 'object') return undefined
  const { content, error } = output as { content?: unknown; error?: unknown }
  if (content !== undefined) return content
  return error && typeof error === 'object'
    ? (error as { content?: unknown }).content
    : undefined
}

/**
 * The `image` blocks of a settled call's result, a failed one's included
 * (`functionResultOutput`), as attachments; none for any other shape.
 */
export function resultPictures(output: unknown): Attachment[] {
  const content = resultContent(output)
  if (!Array.isArray(content)) return []
  const blocks = content.filter(
    (
      block,
    ): block is { mime?: string; data?: string; attachment_id?: string } =>
      !!block &&
      typeof block === 'object' &&
      (block as { type?: unknown }).type === 'image',
  )
  const seen = new Set<string>()
  return blocks
    .map((block, i) => imageBlockAttachment(block, i + 1))
    .filter((picture) => {
      const key = picture.attachmentId ?? picture.dataUrl
      if (!key) return true
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
}

/** A function result's pictures as thumbnails, above its request and response. */
export function ResultPictures({
  output,
  sessionId,
}: {
  output: unknown
  sessionId?: string
}) {
  const pictures = resultPictures(output)
  if (pictures.length === 0) return null
  return (
    <div
      data-result-pictures=""
      className="flex flex-wrap gap-2 border-b border-edge p-3"
    >
      {pictures.map((picture) => (
        <MessagePicture
          key={picture.id}
          picture={picture}
          sessionId={sessionId}
          size="detail"
        />
      ))}
    </div>
  )
}
