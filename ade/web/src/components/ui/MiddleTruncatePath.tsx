import { useLayoutEffect, useRef, useState } from 'react'
import { middleTruncatePath } from '@/lib/middle-truncate'
import { cn } from '@/lib/utils'

let canvas: HTMLCanvasElement | null = null

/** A text-width measure in `el`'s own font. */
function measurer(el: HTMLElement): (text: string) => number {
  canvas ??= document.createElement('canvas')
  const ctx = canvas.getContext('2d')
  if (!ctx) return () => 0
  const style = getComputedStyle(el)
  ctx.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  const spacing = Number.parseFloat(style.letterSpacing) || 0
  return (text) => ctx.measureText(text).width + spacing * text.length
}

/**
 * A path that keeps its start and its final folder name when it runs out
 * of room, dropping the middle the way Finder does
 * (`~/iii/projects/tes…nes/iii-activity-monitor`). It takes the width its
 * container gives it (a flex item that grows, or a block), measures, and
 * re-measures when that width changes. The full path is its tooltip.
 */
/** How the path reads: as its row's own text, a quiet mono suffix beside a
 *  label (`meta`), a mono menu row (`menu`), or a small mono line above a
 *  name, where a sidebar row says where it lives (`caption`). */
const VARIANT = {
  inherit: '',
  meta: 'font-mono text-meta font-normal text-ink-ghost',
  menu: 'font-mono text-xs',
  caption: 'font-mono text-meta font-normal text-ink-faint',
} as const

export function MiddleTruncatePath({
  path,
  className,
  variant = 'inherit',
  title = path,
  keepMono = false,
}: {
  path: string
  className?: string
  variant?: keyof typeof VARIANT
  /** The hover text; the full path by default. */
  title?: string
  /** Keep the monospace face where a surface sets prose in its UI face. */
  keepMono?: boolean
}) {
  const ref = useRef<HTMLSpanElement>(null)
  const [shown, setShown] = useState(path)

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const fit = () => {
      const width = el.clientWidth
      // Not laid out yet (a closed menu, a hidden pane): show it whole.
      if (width <= 0) {
        setShown(path)
        return
      }
      const measure = measurer(el)
      // Half a pixel of slack: canvas and layout round differently.
      setShown(middleTruncatePath(path, (text) => measure(text) <= width + 0.5))
    }
    fit()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(fit)
    observer.observe(el)
    return () => observer.disconnect()
  }, [path])

  return (
    <span
      ref={ref}
      title={title}
      data-middle-truncate=""
      data-keep-mono={keepMono ? '' : undefined}
      className={cn(
        // Grows into its flex row (or fills its block), so its width is the
        // room it has rather than the length of what it shows.
        'block min-w-0 flex-1 overflow-hidden',
        VARIANT[variant],
        className,
      )}
    >
      {/* The end ellipsis is only the fallback for a final name that
          cannot fit even on its own. */}
      <span className="block truncate">{shown}</span>
      {/* The whole path, unseen and flat: a container that sizes to its
          content still asks for the full width, so a path shortened once
          grows back when there is room again. */}
      <span
        aria-hidden
        className="invisible block h-0 overflow-hidden whitespace-nowrap"
      >
        {path}
      </span>
    </span>
  )
}
