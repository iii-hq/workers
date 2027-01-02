import { useId } from 'react'
import { methodLabel } from '@/lib/merge-methods'
import { MERGE_METHODS, type MergeMethod } from '@/lib/repository-settings'
import { ProjectSegments } from './ProjectSegments'

/** The project's own way of merging, or the one for all projects. */
export function ProjectMergeMethodSection({
  method,
  global,
  onChange,
}: {
  /** `null` follows the setting for all. */
  method: MergeMethod | null
  global: MergeMethod | null
  onChange: (method: MergeMethod | null) => void
}) {
  const id = useId()
  return (
    <fieldset
      aria-describedby={`${id}-now`}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">
        Default merge method
      </legend>
      <ProjectSegments<MergeMethod | 'inherit'>
        wrap
        name={`${id}-method`}
        idPrefix={id}
        segments={[
          { value: 'inherit', label: 'Global setting' },
          ...MERGE_METHODS.map((value) => ({
            value,
            label: { merge: 'Merge', squash: 'Squash', rebase: 'Rebase' }[
              value
            ],
          })),
        ]}
        value={method ?? 'inherit'}
        onChange={(next) => onChange(next === 'inherit' ? null : next)}
      />
      <p id={`${id}-now`} className="text-xs text-ink-faint">
        {method
          ? 'Its pull requests start with this method, where the repository allows it.'
          : `Now: ${global ? methodLabel(global) : 'the one last selected on the device'}.`}
      </p>
    </fieldset>
  )
}
