import { type CSSProperties, useId } from 'react'
import type { ProjectColor } from '@/lib/backend/projects'
import { cn } from '@/lib/utils'

/** The folder glyph: one shape for a project and for any folder. */
export const FolderGlyph = ProjectDot

/**
 * A project's mark (chat-projects §0.6): a folder filled with the project's
 * colour, 16px beside its name and 20px as a swatch in the project dialog.
 * A project is a set of folders, so the mark says what it is and its colour
 * says which one. The colour is the glyph tone of the same name, so it reads
 * in both themes.
 */
export function ProjectDot({
  color,
  size = 'dot',
  className,
}: {
  /** Absent: a plain folder, in the quiet ink (a folder that is no project). */
  color?: ProjectColor
  size?: 'dot' | 'swatch'
  className?: string
}) {
  // Filled by variable, not `currentColor`: a menu row's hover recolours
  // every descendant's ink (`**:text-foreground`), which would take the
  // project's colour away. A project paints its swatch's top-to-bottom
  // gradient on the front panel and the swatch's deeper end on the back
  // one (the tab); a plain folder (no project) is the quiet ink.
  // An id fit for `url(#…)`: React's own carries characters CSS would
  // need escaped.
  const gradientId = `folder-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`
  const top = color
    ? `var(--color-project-${color}-top)`
    : 'var(--color-muted-foreground)'
  const bottom = color
    ? `var(--color-project-${color}-bottom)`
    : 'var(--color-muted-foreground)'
  const back = color
    ? `var(--color-project-${color}-bottom)`
    : 'var(--color-ink-faint)'
  return (
    // biome-ignore lint/a11y/noSvgWithoutTitle: decorative; the project's name sits beside it.
    <svg
      aria-hidden
      data-project-color={color}
      viewBox="0 0 20 20"
      style={
        {
          '--folder-top': top,
          '--folder-bottom': bottom,
          '--folder-back': back,
        } as CSSProperties
      }
      className={cn(
        'shrink-0',
        size === 'dot' ? 'size-4' : 'size-5',
        className,
      )}
    >
      {/* The back panel (with the tab) is the swatch's deeper end, the
          front panel over it its gradient, so the folder has depth without a
          stroke and stays clean on a light or dark ground. */}
      <defs>
        <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" className="project-folder-stop-top" />
          <stop offset="1" className="project-folder-stop-bottom" />
        </linearGradient>
      </defs>
      <path
        className="fill-(--folder-back)"
        d="M2 5.25C2 4.01 3 3 4.25 3h3.33c.53 0 1.04.21 1.41.59L10.4 5h5.35C16.99 5 18 6 18 7.25V9H2V5.25Z"
      />
      <rect
        fill={`url(#${gradientId})`}
        x="2"
        y="7"
        width="16"
        height="10"
        rx="2.25"
      />
    </svg>
  )
}
