import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { Switch } from '@/components/shadcn/switch'
import { setModelsHidden, useHiddenModels } from '@/lib/hidden-models'
import type { ModelOption } from '@/types/chat'
import { formatModelLabel } from './model-picker-presentation'

/** Fewer than this are found by looking. */
const FILTER_FROM = 9

/** Which of these models the model picker lists for a harness. */
export function ShownModels({
  harness,
  options,
}: {
  harness: string
  options: ModelOption[]
}) {
  const id = useId()
  const [filter, setFilter] = useState('')
  const hidden = new Set(useHiddenModels()[harness])
  if (options.length === 0) return null
  const ids = options.map((option) => option.id)
  const shown = ids.filter((one) => !hidden.has(one)).length
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean)
  const rows = options
    .map((option) => ({ id: option.id, name: formatModelLabel(option.label) }))
    .filter((row) =>
      words.every((word) =>
        `${row.name} ${row.id}`.toLowerCase().includes(word),
      ),
    )
  // The button does what is in sight, not what a filter leaves out.
  const inSight = rows.map((row) => row.id)
  const hides = inSight.some((one) => !hidden.has(one))
  return (
    <section aria-labelledby={`${id}-title`} data-shown-models={harness}>
      <div className="flex items-center gap-2">
        <h3 id={`${id}-title`} className="text-sm font-medium text-ink">
          Models in the picker
        </h3>
        <span className="flex-1 text-xs text-ink-faint">
          {shown} of {ids.length}
        </span>
        <Button
          type="button"
          variant="quiet"
          size="xs"
          disabled={rows.length === 0}
          onClick={() => setModelsHidden(harness, inSight, hides)}
        >
          {hides ? 'Hide all' : 'Show all'}
        </Button>
      </div>
      {options.length >= FILTER_FROM ? (
        <Input
          type="search"
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
          onKeyDown={(event) => {
            // The first Escape clears the filter, the next one closes.
            if (event.key !== 'Escape' || filter === '') return
            event.preventDefault()
            event.stopPropagation()
            setFilter('')
          }}
          placeholder="Filter models"
          aria-label="Filter models"
          className="mt-2"
        />
      ) : null}
      <ul className="mt-2 flex flex-col">
        {rows.map((row) => (
          <li key={row.id} className="flex min-h-9 items-center gap-3">
            <label
              htmlFor={`${id}-${row.id}`}
              className="min-w-0 flex-1 truncate text-sm text-ink"
            >
              {row.name}
            </label>
            <Switch
              id={`${id}-${row.id}`}
              checked={!hidden.has(row.id)}
              onCheckedChange={(on) => setModelsHidden(harness, [row.id], !on)}
            />
          </li>
        ))}
      </ul>
      {rows.length === 0 ? (
        <p className="py-2 text-sm text-ink-faint">No models match.</p>
      ) : null}
    </section>
  )
}
