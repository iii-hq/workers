'use client'

import { NativeUiPreview, type NativeUiPreviewProps, type WebHost } from '@iii-dev/native-ui-web'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { calls, observers } from '@/lib/fixtures'

/** Whether an element is near the screen; with `keep`, whether it ever was. */
export function useNear(margin = 500, keep = false): [(el: HTMLElement | null) => void, boolean] {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [near, setNear] = useState(false)
  useEffect(() => {
    if (!el) return
    if (typeof IntersectionObserver === 'undefined') {
      setNear(true)
      return
    }
    const io = new IntersectionObserver(
      (entries) => {
        const is = entries.at(-1)?.isIntersecting ?? false
        if (is) setNear(true)
        else if (!keep) setNear(false)
      },
      { rootMargin: `${margin}px 0px` },
    )
    io.observe(el)
    return () => io.disconnect()
  }, [el, margin, keep])
  return [setEl, near]
}

/**
 * Lays `children` out `width` px wide and draws them as wide as the box is: a whole screen in a card. The height
 * follows the box's.
 */
export function Fit({
  width: asked,
  narrow,
  children,
  max = 1,
}: {
  width: number
  /** The width in a box under 520 px, where the other would be too small to read. */
  narrow?: number
  children: ReactNode | ((width: number) => ReactNode)
  max?: number
}) {
  const box = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState<{ w: number; h: number } | null>(null)
  const width = narrow && size && size.w < 520 ? narrow : asked
  useEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => setSize({ w: el.clientWidth, h: el.clientHeight })
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const scale = size?.w ? Math.min(max, size.w / width) : 0
  return (
    <div ref={box} className="fit">
      {scale > 0 && size ? (
        <div style={{ width: size.w / scale, height: size.h / scale, transform: `scale(${scale})` }}>
          {typeof children === 'function' ? children(width) : children}
        </div>
      ) : null}
    </div>
  )
}

/** One of the site's apps (examples/), running in the box while it is near the screen. */
export function Live({
  bundle,
  width,
  narrow,
  wide,
  still,
  keep,
  onHost,
  ...rest
}: {
  bundle: string
  /** The window it believes it is in, px; the box shows it smaller. */
  width: number
  /** The window's width when the box is a phone's (Fit). */
  narrow?: number
  wide?: boolean
  /** A picture that moves: it takes no touch and no focus (the card around it is a link). */
  still?: boolean
  /** It goes on where it was when it is far from the screen. */
  keep?: boolean
  onHost?: (host: WebHost | null) => void
} & Pick<NativeUiPreviewProps, 'env' | 'theme'>) {
  const [ref, near] = useNear(500, keep)
  return (
    <div ref={ref} className="live ph-no-capture" inert={still || undefined}>
      {near ? (
        <Fit width={width} narrow={narrow}>
          {(w) => (
            <NativeUiPreview
              src={bundle}
              ns="docs"
              windowClass={wide && w === width ? 'wide' : 'compact'}
              calls={calls}
              observers={observers}
              onHost={onHost}
              style={{ height: '100%' }}
              {...rest}
              hostOptions={{ ownPages: true }}
            />
          )}
        </Fit>
      ) : null}
    </div>
  )
}
