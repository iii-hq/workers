import { use } from 'react'
import { ReasoningEffortSlider } from '../../../ReasoningEffortSlider'
import { DockedPickerContext } from '../../docked-context'
import type { PickerLook } from '../look'

/** The levels as one slider. */
export const Effort: PickerLook['Levels'] = ({ levels, note, alone }) => {
  const { disabled } = use(DockedPickerContext)
  const chosen = levels.find((level) => level.selected)
  // Its options stand there alone: there is no scale to speak of.
  if (levels.length === 0 && !alone) return null
  if (levels.length < 2)
    return (
      <div className="flex min-h-6 items-baseline justify-between gap-3 text-sm">
        <span className="font-medium text-ink">Reasoning effort</span>
        <span className="text-ink-faint">Fixed for this model</span>
      </div>
    )
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: Left lowers the level here, and goes back to the models only from the lowest
    <div
      data-effort-levels
      onKeyDown={(event) => {
        if (event.key === 'ArrowLeft' && !levels[0]?.selected)
          event.stopPropagation()
      }}
    >
      <ReasoningEffortSlider
        options={levels.map(({ id, label, description, disabled }) => ({
          effort: id,
          // The button says which one that is; here it has to fit under a dot.
          label: label.startsWith('Default (') ? 'Default' : label,
          ...(description ? { description } : {}),
          ...(disabled ? { disabled } : {}),
        }))}
        value={chosen?.id ?? ''}
        onChange={(next) => levels.find(({ id }) => id === next)?.onPick()}
        disabled={disabled || levels.every((level) => level.disabled)}
        layout="stacked"
      />
      {(note ?? chosen?.note) ? (
        <p className="mt-1.5 text-xs text-ink-faint">{note ?? chosen?.note}</p>
      ) : null}
    </div>
  )
}
