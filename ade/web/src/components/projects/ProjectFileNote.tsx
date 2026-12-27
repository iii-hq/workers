import type { ProjectFile } from '@/lib/backend/project-file'
import { tildePath } from '@/lib/backend/projects'

/** So many fields are named; a file can have thousands. */
const NAMED = 3

/**
 * "Edit project": what in the repository's own file doesn't count. Nothing when
 * all of it does.
 */
export function ProjectFileNote({ file }: { file: ProjectFile }) {
  const said = noteOf(file)
  if (!said) return null
  return (
    <p
      data-project-file-note=""
      title={tildePath(file.path)}
      className="text-xs wrap-break-word text-ink-faint"
    >
      {said}
    </p>
  )
}

function noteOf({
  path,
  error,
  ignored,
  moreIgnored,
}: ProjectFile): string | null {
  const name = path.split(/[/\\]/).at(-1)
  if (error) return `Nothing in ${name} counts: ${error}`
  if (ignored.length === 0) return null
  const named = ignored
    .slice(0, NAMED)
    // In quotes: a name can be empty, or differ by a blank.
    .map(({ field, reason }) => `"${field}" (${reason})`)
  const more = ignored.length + moreIgnored - named.length
  if (more > 0) named.push(`${more} more`)
  return `Left out of ${name}: ${named.join(', ')}`
}
