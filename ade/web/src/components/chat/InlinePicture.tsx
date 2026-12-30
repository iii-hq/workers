import { type Ref, useEffect, useState } from 'react'
import { flushSync } from 'react-dom'
import {
  knownPictureSize,
  learnPictureSize,
  onceOutOfView,
  type PictureSize,
  wouldMoveText,
} from '@/lib/picture-size'

/**
 * A Markdown picture that has its room before it is there. Seen before, it
 * takes exactly the room it took then; else 16:9, up to 480px wide (T3 Code's
 * numbers), until it is loaded. One that arrives in front of a reader stays
 * inside that room, or the text below would jump, until it is out of view.
 * Key it by `src`: a new address is a new picture.
 */
export function InlinePicture({
  src,
  onBroken,
  ...img
}: {
  src: string
  alt: string
  title?: string
  loading?: 'lazy'
  tabIndex?: number
  ref?: Ref<HTMLImageElement>
  /** Nothing to draw: the caller puts something else there, without room. */
  onBroken: () => void
}) {
  const [size, setSize] = useState(() => knownPictureSize(src))
  const [arrived, setArrived] = useState<{
    picture: HTMLImageElement
    size: PictureSize
  } | null>(null)
  useEffect(() => {
    if (!arrived) return
    return onceOutOfView(arrived.picture, () => {
      setSize(arrived.size)
      setArrived(null)
    })
  }, [arrived])
  return (
    // biome-ignore lint/a11y/useAltText: `alt` is required, in `img`.
    <img
      {...img}
      className="chat-prose-image"
      src={src}
      // With both, the browser knows the ratio before the first byte.
      width={size?.width}
      height={size?.height}
      data-room={size ? undefined : 'kept'}
      data-arrived={arrived ? '' : undefined}
      onLoad={(event) => {
        const picture = event.currentTarget
        const real = learnPictureSize(src, picture)
        if (!real) return
        if (wouldMoveText(picture)) setArrived({ picture, size: real })
        // Drawn at once: a chat that opens lands for the last time any moment.
        else flushSync(() => setSize(real))
      }}
      onError={onBroken}
    />
  )
}
