import { SegmentedControl } from '@iii-dev/console-ui'
import type { Choice } from './choice'
import { sourceOf } from './source'
import { shown } from './usage'

/** In iii or everywhere and, with several workers that know it, whose numbers. */
export function Where({
  choice,
  sources,
  onChange,
}: {
  choice: Choice
  sources: readonly string[]
  onChange: (next: Partial<Choice>) => void
}) {
  return (
    <>
      <SegmentedControl
        aria-label="Where it was used"
        variant="radio"
        value={choice.where}
        options={[
          { value: 'iii', label: 'In iii' },
          { value: 'everywhere', label: 'Everywhere' },
        ]}
        onChange={(where) => onChange({ where })}
      />
      {choice.where === 'everywhere' && sources.length > 1 ? (
        <SegmentedControl
          aria-label="Whose numbers"
          variant="radio"
          value={sourceOf(sources, choice.source) ?? ''}
          options={sources.map((worker) => ({ value: worker, label: shown(worker) }))}
          onChange={(source) => onChange({ source })}
        />
      ) : null}
    </>
  )
}
