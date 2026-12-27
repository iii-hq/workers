/*
 * T3 Code's `ProjectMonogram.tsx`: one or two letters on a tile, here in the
 * project's own colour.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import type { CSSProperties } from 'react'
import type { ProjectColor } from '@/lib/backend/projects'
import { countProjectMonogramGraphemes } from '@/lib/project-monogram'
import { cn } from '@/lib/utils'

export function ProjectMonogram({
  text,
  color,
  className,
}: {
  text: string
  color: ProjectColor
  className?: string
}) {
  // Wrap the tile to avoid menu/button SVG margin trimming.
  return (
    <span
      aria-hidden="true"
      data-project-icon="letters"
      className={cn(
        'inline-flex size-4 shrink-0 items-center justify-center',
        className,
      )}
    >
      {/* biome-ignore lint/a11y/noSvgWithoutTitle: decorative; the project's name sits beside it. */}
      <svg
        viewBox="0 0 16 16"
        style={
          {
            '--project-letters': `var(--color-project-${color}-bottom)`,
          } as CSSProperties
        }
        className="project-letters size-full overflow-hidden rounded-xs select-none"
      >
        <text
          x="8"
          y="10.8"
          textAnchor="middle"
          fontSize="8.25"
          fontWeight="700"
          textLength={countProjectMonogramGraphemes(text) === 1 ? 6 : 12}
          lengthAdjust="spacingAndGlyphs"
          textRendering="geometricPrecision"
        >
          {text}
        </text>
      </svg>
    </span>
  )
}
