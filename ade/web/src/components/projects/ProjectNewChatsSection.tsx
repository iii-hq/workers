import { useId } from 'react'
import {
  DefaultModelPicker,
  useSelectionNote,
} from '@/components/chat/DefaultModelPicker'
import type { HarnessCatalog } from '@/lib/harnesses'
import type { ModelSelection } from '@/lib/new-chats'
import { type ProjectSegment, ProjectSegments } from './ProjectSegments'

export type ProjectNewChatsMode = 'inherit' | 'set'

const SEGMENTS: ProjectSegment<ProjectNewChatsMode>[] = [
  { value: 'inherit', label: 'Global setting' },
  { value: 'set', label: 'Its own' },
]

/**
 * The project dialog's "Model for new chats": the global setting, or a model
 * of the project's own. The dialog keeps the draft and sends it with
 * `harness::projects::create|update` (`new_chats`).
 */
export function ProjectNewChatsSection({
  mode,
  onModeChange,
  selection,
  onSelectionChange,
  catalog,
  error,
}: {
  mode: ProjectNewChatsMode
  onModeChange: (next: ProjectNewChatsMode) => void
  selection: ModelSelection | null
  onSelectionChange: (next: ModelSelection) => void
  catalog: HarnessCatalog
  error?: string
}) {
  const ids = useId()
  const why = useSelectionNote(mode === 'set' ? selection : null, catalog)
  const text =
    error ??
    (mode === 'set' ? why : null) ??
    (mode === 'inherit'
      ? 'Follows the model in Settings.'
      : 'Model for new chats in this project.')
  return (
    <fieldset
      data-project-new-chats=""
      aria-describedby={`${ids}-hint`}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">
        Model for new chats
      </legend>
      <ProjectSegments
        name={`${ids}-mode`}
        idPrefix={ids}
        segments={SEGMENTS}
        value={mode}
        onChange={onModeChange}
      />
      {mode === 'set' ? (
        <DefaultModelPicker
          selection={selection}
          onChange={onSelectionChange}
          catalog={catalog}
          note={why}
          className="w-64 max-w-full pt-1"
        />
      ) : null}
      <p
        id={`${ids}-hint`}
        role={error ? 'alert' : undefined}
        className={
          error
            ? 'text-xs leading-5 text-alert'
            : 'text-xs leading-5 text-ink-faint'
        }
      >
        {text}
      </p>
    </fieldset>
  )
}
