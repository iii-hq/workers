import { useId } from 'react'
import { ProjectSegments } from './ProjectSegments'

/** Whether agents' credits go when something is merged in this project. */
export function ProjectAgentCreditsSection({
  removes,
  global,
  onChange,
}: {
  /** `null` follows the setting for all. */
  removes: boolean | null
  global: boolean
  onChange: (removes: boolean | null) => void
}) {
  const id = useId()
  const say = (on: boolean) => (on ? 'Removed' : 'Kept')
  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="mb-2 text-sm font-medium text-ink">
        Agent credits when merging
      </legend>
      <ProjectSegments<'inherit' | 'on' | 'off'>
        wrap
        name={`${id}-credits`}
        idPrefix={id}
        segments={[
          { value: 'inherit', label: `Global setting (${say(global)})` },
          { value: 'on', label: 'Remove' },
          { value: 'off', label: 'Keep' },
        ]}
        value={removes === null ? 'inherit' : removes ? 'on' : 'off'}
        onChange={(next) => onChange(next === 'inherit' ? null : next === 'on')}
      />
    </fieldset>
  )
}
