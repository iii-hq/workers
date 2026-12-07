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
  // project's colour away.
  const tone = color ? `var(--color-glyph-${color})` : 'var(--color-ink-faint)'
  return (
    // biome-ignore lint/a11y/noSvgWithoutTitle: decorative; the project's name sits beside it.
    <svg
      aria-hidden
      data-project-color={color}
      viewBox="0 0 20 20"
      className={cn(
        'shrink-0',
        size === 'dot' ? 'size-4' : 'size-5',
        className,
      )}
    >
      {/* The tab and the body, one rounded shape; a lighter lip on the body
          gives the folder its depth without a stroke. */}
      <path
        style={{ fill: tone }}
        d="M2.5 5.25A2.25 2.25 0 0 1 4.75 3h3.07c.6 0 1.17.24 1.59.66l1.1 1.09h4.74a2.25 2.25 0 0 1 2.25 2.25v7.75A2.25 2.25 0 0 1 15.25 17H4.75a2.25 2.25 0 0 1-2.25-2.25V5.25Z"
      />
      <path
        fill="white"
        fillOpacity={0.22}
        d="M2.5 8.25A1.25 1.25 0 0 1 3.75 7h12.5a1.25 1.25 0 0 1 1.25 1.25V8.5H2.5v-.25Z"
      />
    </svg>
  )
}
