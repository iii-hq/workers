import { useId } from 'react'
import inkUrl from '@/icons/iii-ink.svg?url'
import whiteUrl from '@/icons/iii-white.svg?url'
import {
  III_MARK_DOTS,
  III_MARK_STEMS,
  III_MARK_TRADEMARK,
  III_MARK_VIEWBOX,
} from '@/lib/iii-mark'
import { cn } from '@/lib/utils'

interface WordmarkProps {
  className?: string
  /**
   * `inset` is a recessed, low-contrast treatment for large decorative
   * placements; `loading` pulses the columns; `assemble` builds the mark once
   * — stems rise, then the dots land — for a moment worth marking, such as
   * finishing setup. `live` is the chrome's mark: inline, ink-coloured, and
   * it answers a hover by lifting its dots in sequence (`icon-motion.css`).
   */
  appearance?: 'default' | 'inset' | 'loading' | 'assemble' | 'live'
  /**
   * `auto` swaps ink/white with `[data-theme]` (default). `ink` and `inverse`
   * pin a variant for panels that don't follow the page theme.
   */
  tone?: 'auto' | 'ink' | 'inverse'
}

const IMG_CLASS = 'h-[32px] mx-[6px] w-auto shrink-0'

const ASSEMBLE_STEM_DELAY = [
  '',
  '[animation-delay:90ms]',
  '[animation-delay:180ms]',
]
const ASSEMBLE_DOT_DELAY = [
  '[animation-delay:300ms]',
  '[animation-delay:390ms]',
  '[animation-delay:480ms]',
]

function WordmarkGlyphs({
  animated = false,
  assemble = false,
  live = false,
  trademark = true,
}: {
  animated?: boolean
  assemble?: boolean
  live?: boolean
  trademark?: boolean
}) {
  return (
    <>
      {III_MARK_STEMS.map((stem, index) => (
        <g
          key={stem.x}
          className={cn(
            animated && 'model-waiting-wordmark-segment',
            animated && index === 1 && '[animation-delay:120ms]',
            animated && index === 2 && '[animation-delay:240ms]',
            live && 'wordmark-live__col',
          )}
        >
          <rect
            {...stem}
            className={cn(
              assemble && 'wordmark-assemble-stem',
              assemble && ASSEMBLE_STEM_DELAY[index],
              live && 'wordmark-live__stem',
            )}
          />
          <rect
            {...III_MARK_DOTS[index]}
            className={cn(
              assemble && 'wordmark-assemble-dot',
              assemble && ASSEMBLE_DOT_DELAY[index],
              live && 'wordmark-live__dot',
            )}
          />
        </g>
      ))}
      {trademark ? <path d={III_MARK_TRADEMARK} /> : null}
    </>
  )
}

/**
 * The "iii" wordmark from brand SVGs (`iii-ink.svg` / `iii-white.svg`).
 */
export function Wordmark({
  className,
  appearance = 'default',
  tone = 'auto',
}: WordmarkProps) {
  const filterId = `iii-inset-${useId().replaceAll(':', '')}`

  if (appearance === 'loading') {
    return (
      <svg
        viewBox={III_MARK_VIEWBOX}
        aria-hidden="true"
        className={cn('size-6 shrink-0 fill-ink', className)}
      >
        <WordmarkGlyphs animated trademark={false} />
      </svg>
    )
  }

  if (appearance === 'assemble') {
    return (
      <svg
        viewBox={III_MARK_VIEWBOX}
        role="img"
        aria-label="iii"
        className={cn('size-12 shrink-0 fill-ink', className)}
      >
        <WordmarkGlyphs assemble trademark={false} />
      </svg>
    )
  }

  if (appearance === 'live') {
    // The hover lives on the wrapper, not the `<svg>`: the mark is mostly
    // gaps, and a hover that dropped out between the columns would flicker.
    return (
      <span role="img" aria-label="iii" className="wordmark-live">
        <svg
          viewBox={III_MARK_VIEWBOX}
          aria-hidden="true"
          className={cn('size-6 shrink-0 fill-ink', className)}
        >
          <WordmarkGlyphs live trademark={false} />
        </svg>
      </span>
    )
  }

  if (appearance === 'inset') {
    return (
      <svg
        viewBox={III_MARK_VIEWBOX}
        role="img"
        aria-label="iii"
        className={cn('size-16 shrink-0 fill-ink-disabled/45', className)}
      >
        <defs>
          <filter
            id={filterId}
            x="-10%"
            y="-10%"
            width="120%"
            height="120%"
            colorInterpolationFilters="sRGB"
          >
            <feGaussianBlur in="SourceAlpha" stdDeviation="20" result="blur" />
            <feOffset in="blur" dy="18" result="offsetBlur" />
            <feComposite
              in="SourceAlpha"
              in2="offsetBlur"
              operator="out"
              result="innerCut"
            />
            <feFlood
              result="shadowColor"
              className="[flood-color:#0a0a0a] [flood-opacity:0.32]"
            />
            <feComposite
              in="shadowColor"
              in2="innerCut"
              operator="in"
              result="innerShadow"
            />
            <feComposite in="innerShadow" in2="SourceGraphic" operator="over" />
          </filter>
        </defs>
        <g filter={`url(#${filterId})`}>
          <WordmarkGlyphs />
        </g>
      </svg>
    )
  }

  const sizeClass = cn(IMG_CLASS, className)

  if (tone === 'ink') {
    return (
      <img
        data-broadcast-safe=""
        src={inkUrl}
        alt="iii"
        className={sizeClass}
      />
    )
  }

  if (tone === 'inverse') {
    return (
      <img
        data-broadcast-safe=""
        src={whiteUrl}
        alt="iii"
        className={sizeClass}
      />
    )
  }

  return (
    <span role="img" aria-label="iii" className="inline-flex">
      <img
        data-broadcast-safe=""
        src={inkUrl}
        alt=""
        aria-hidden
        className={cn(sizeClass, '[html[data-theme=dark]_&]:hidden')}
      />
      <img
        data-broadcast-safe=""
        src={whiteUrl}
        alt=""
        aria-hidden
        className={cn(sizeClass, 'hidden [html[data-theme=dark]_&]:inline')}
      />
    </span>
  )
}
