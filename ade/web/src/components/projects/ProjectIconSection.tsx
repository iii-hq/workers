import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type {
  ProjectIconKind,
  ProjectIconWrite,
} from '@/lib/backend/project-icon'
import { type IconProject, ProjectIconPreview } from './ProjectIcon'
import {
  ProjectIconPickerDialog,
  projectIconName,
} from './ProjectIconPickerDialog'

/**
 * The project dialog's "Icon": what stands for the project now, a picker to
 * change it, "Only the colour" for the plain folder and "Automatic" to take
 * the choice away. The dialog keeps the pick and sends it with its other
 * fields.
 */
export function ProjectIconSection({
  project,
  kinds,
  picked,
  onPick,
  error,
}: {
  /** With the name and colour the dialog has now. */
  project: IconProject
  /** The kinds the harness takes (never empty: no row without them). */
  kinds: readonly ProjectIconKind[]
  /** Picked and not saved; undefined leaves the stored icon. */
  picked: ProjectIconWrite | undefined
  onPick: (icon: ProjectIconWrite) => void
  error?: string
}) {
  const id = useId()
  const [picking, setPicking] = useState(false)
  const current = picked ?? project.icon
  const chosen = current !== undefined && current.kind !== 'none'
  const pickable = kinds.filter((kind) => kind !== 'folder')
  return (
    <fieldset
      data-project-icon-row=""
      aria-describedby={error ? `${id}-error` : undefined}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">Icon</legend>
      <div className="flex flex-wrap items-center gap-2">
        <ProjectIconPreview project={project} picked={picked} />
        <span className="min-w-0 flex-1 truncate text-sm text-ink-faint">
          {projectIconName(current)}
        </span>
        {chosen ? (
          <Button
            type="button"
            variant="quiet"
            onClick={() => onPick({ kind: 'none' })}
          >
            Automatic
          </Button>
        ) : null}
        {kinds.includes('folder') && current?.kind !== 'folder' ? (
          <Button
            type="button"
            variant="quiet"
            onClick={() => onPick({ kind: 'folder' })}
          >
            Only the colour
          </Button>
        ) : null}
        {pickable.length > 0 ? (
          <Button
            type="button"
            variant="secondary"
            onClick={() => setPicking(true)}
          >
            Choose icon
          </Button>
        ) : null}
      </div>
      {error ? (
        <p id={`${id}-error`} role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
      {pickable.length > 0 ? (
        <ProjectIconPickerDialog
          project={project}
          picked={picked}
          kinds={pickable}
          open={picking}
          onOpenChange={setPicking}
          onSelect={onPick}
        />
      ) : null}
    </fieldset>
  )
}
