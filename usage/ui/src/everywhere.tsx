import { SegmentedControl } from '@iii-dev/console-ui'
import type { Choice } from './choice'
import { type Models, percent, shown } from './usage'

/** What `usage::everywhere` answers: also what was used outside iii. */
export interface Everywhere {
  sources: string[]
  source: Source | null
  models: Models | null
  models_missing?: string
}

export interface Source {
  worker: string
  title: string
  until_ms: number
  /** Any other provider is only in iii. */
  providers: string[]
  in_iii: { tokens: number; of: number } | null
  fits: boolean
  iii_from: string | null
  iii_missing?: string
}

/** The worker to ask; null when there are several and none was picked. */
export function sourceOf(sources: readonly string[], picked: string | undefined): string | null {
  const found = sources.find((worker) => worker === picked)
  return found ?? (sources.length === 1 ? sources[0] : null)
}

/** Where the numbers are from, in sentences. */
export function told(source: Source, from: string): string[] {
  const until = new Date(source.until_ms).toISOString().slice(0, 16).replace('T', ' ')
  const lines = [`From ${shown(source.title)} (${shown(source.worker)}), up to ${until} UTC.`]
  if (source.iii_missing) lines.push(`iii's own chats are not in it: ${source.iii_missing}`)
  else if (!source.fits) lines.push('It has less than iii counted on the same days, so something is missing in it.')
  else if (source.in_iii) {
    const share = percent(source.in_iii.tokens / source.in_iii.of)
    lines.push(`${share} of these tokens were in iii, on the days that both know.`)
  }
  if (source.iii_from && source.iii_from > from) {
    lines.push(`What was used only in iii is counted since ${source.iii_from}.`)
  }
  return lines
}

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
