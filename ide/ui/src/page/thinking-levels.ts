/* The reasoning levels Generate can run at: the model's own, as the router
   lists them, so a level that is new shows with the model that has it. */

export interface Level {
  value: string
  label: string
  detail: string | null
}

export const MODEL_DEFAULT: Level = { value: 'default', label: 'Model default', detail: 'No reasoning override' }

/** Words for the levels most models share. */
const KNOWN: readonly Level[] = [
  { value: 'off', label: 'Off', detail: 'No reasoning' },
  { value: 'minimal', label: 'Minimal', detail: 'Fastest, barely thinks' },
  { value: 'low', label: 'Low', detail: 'Quick, enough for most diffs' },
  { value: 'medium', label: 'Medium', detail: 'Balanced' },
  { value: 'high', label: 'High', detail: 'Slower, for large or subtle changes' },
  { value: 'xhigh', label: 'Extra high', detail: 'Slowest, most thorough' },
]

const asObject = (value: unknown): Record<string, unknown> =>
  value !== null && typeof value === 'object' ? (value as Record<string, unknown>) : {}
const text = (value: unknown) => (typeof value === 'string' && value.trim() ? value.trim() : null)

/**
 * The levels of a `router::models::list` row, in its order and words; `null`
 * where an older router describes nothing.
 */
export function levelsOf(row: unknown): Level[] | null {
  const described = asObject(row).option_descriptors
  if (!Array.isArray(described)) return null
  const effort = described.map(asObject).find((option) => option.role === 'reasoning')
  const options = Array.isArray(effort?.options) ? effort.options.map(asObject) : []
  return options.flatMap((option) => {
    const value = text(option.id)
    if (value === null || value === MODEL_DEFAULT.value) return []
    const known = KNOWN.find((level) => level.value === value)
    return [
      {
        value,
        label: text(option.label) ?? known?.label ?? value,
        detail: text(option.description) ?? known?.detail ?? null,
      },
    ]
  })
}

/** What to choose from: the model's default first, then its levels. */
export function levelChoices(levels: Level[] | null | undefined): Level[] {
  return [MODEL_DEFAULT, ...(levels ?? KNOWN.filter((level) => level.value !== 'off'))]
}

/** `value` as people read it. */
export function levelLabel(value: string | undefined, levels: Level[] | null | undefined): string {
  if (value === undefined) return MODEL_DEFAULT.label
  const level = levelChoices(levels).find((choice) => choice.value === value)
  return level?.label ?? KNOWN.find((known) => known.value === value)?.label ?? value
}

/**
 * `value`, or the default where the model picked next does not have it. A model
 * whose row is not here (yet) keeps it.
 */
export function levelFor(value: string, levels: Level[] | null | undefined): string {
  if (levels === undefined) return value
  return levelChoices(levels).some((choice) => choice.value === value) ? value : MODEL_DEFAULT.value
}
