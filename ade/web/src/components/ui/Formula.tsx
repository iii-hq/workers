import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useLoadedMath } from '@/lib/math/load'
import { cn } from '@/lib/utils'

/**
 * One formula. One that can't be set shows what was written. A wide or very
 * tall one scrolls in its own box, which also keeps anything a formula draws
 * outside its place off the page. Copying takes `source`
 * (`lib/math/selection.ts`).
 *
 * From T3 Code (MIT, Copyright (c) 2026 T3 Tools Inc., see `ade/NOTICE`).
 */
export function Formula({
  tex,
  source,
  display,
}: {
  tex: string
  source: string
  display: boolean
}) {
  const math = useLoadedMath()
  const viewportRef = useRef<HTMLSpanElement>(null)
  const contentRef = useRef<HTMLSpanElement>(null)
  const [wide, setWide] = useState(false)
  const [tall, setTall] = useState(false)
  useLayoutEffect(() => {
    const viewport = viewportRef.current
    const content = contentRef.current
    if (!viewport || !content || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      setWide(viewport.scrollWidth > viewport.clientWidth)
      // Not `scrollHeight`: letters reach a little out of their lines.
      setTall(content.offsetHeight > viewport.clientHeight)
    })
    observer.observe(viewport)
    observer.observe(content)
    return () => observer.disconnect()
  }, [])
  const html = math?.typeset(tex.trim(), display) ?? null
  // The same object as long as the formula is the same: React would write a new
  // one into the page again, and a selection in it would be gone.
  const inner = useMemo(() => (html === null ? null : { __html: html }), [html])
  return (
    <span
      // Also inside a text that runs from the right, which would turn it round.
      dir="ltr"
      data-math={display ? 'display' : 'inline'}
      // One shown as written is text like any other: a part of it is a part.
      data-math-source={html === null ? undefined : source}
      className={cn(
        'max-w-full font-normal not-italic',
        display ? 'my-3 block' : 'inline-block align-middle',
      )}
    >
      <span
        ref={viewportRef}
        className={cn(
          'relative block max-h-160 max-w-full overflow-x-auto px-0.5 py-0.75 focus-visible:ring-3 focus-visible:outline-none',
          tall ? 'overflow-y-auto' : 'overflow-y-hidden',
        )}
        // Only one that scrolls is a stop for the keyboard.
        {...(wide || tall
          ? {
              tabIndex: 0,
              role: 'group',
              'aria-label': 'Formula, scrolls',
            }
          : null)}
      >
        <span
          ref={contentRef}
          className={cn(
            'inline-block',
            html === null
              ? 'whitespace-pre-wrap'
              : 'w-max whitespace-nowrap [&_.katex-display]:m-0',
            display && 'min-w-full',
          )}
          {...(inner === null
            ? { children: source }
            : // KaTeX escapes what it is given and, untrusted, draws only.
              { dangerouslySetInnerHTML: inner })}
        />
      </span>
    </span>
  )
}
