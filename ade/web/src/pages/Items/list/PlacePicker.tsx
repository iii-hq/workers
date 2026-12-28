import { FolderGit2 } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Label } from '@/components/shadcn/label'
import { EmptyState } from '@/components/ui/EmptyState'
import { type Place, placeKey, samePlace } from '../api/places'
import type { ItemKind } from '../types'
import { nounOf, placeName } from './words'

/** Everyone's items of a whole service are no list, so it asks for places. */
export function PlacePicker({
  kind,
  places,
  onChoose,
  onBack,
}: {
  kind: ItemKind
  places: readonly Place[]
  onChoose: (places: Place[]) => void
  onBack: () => void
}) {
  const [ticked, setTicked] = useState<Place[]>([])
  // The places change with the service: only what is shown is chosen.
  const chosen = ticked.filter((place) =>
    places.some((one) => samePlace(one, place)),
  )
  const id = useId()
  if (places.length === 0)
    return (
      <EmptyState
        icon={FolderGit2}
        title="No place to choose from"
        description="The places come from the rows that were loaded, and there are none yet."
        action={{ label: 'Back to mine', onClick: onBack }}
      />
    )
  return (
    <form
      className="flex flex-col gap-3 px-3 py-4"
      onSubmit={(event) => {
        event.preventDefault()
        onChoose(chosen)
      }}
    >
      <div>
        <h2 className="text-sm font-medium">Where should it look?</h2>
        <p className="text-xs text-ink-faint">
          Everyone’s {nounOf(kind)} are shown for the places you choose. These
          are the places of the rows loaded.
        </p>
      </div>
      <ul className="flex flex-col gap-2">
        {places.map((place, index) => (
          <li key={placeKey(place)} className="flex items-center gap-2">
            <Checkbox
              id={`${id}-${index}`}
              checked={chosen.some((one) => samePlace(one, place))}
              onCheckedChange={(on) =>
                setTicked(
                  on
                    ? [...chosen, place]
                    : chosen.filter((one) => !samePlace(one, place)),
                )
              }
            />
            <Label htmlFor={`${id}-${index}`} className="min-w-0">
              <span dir="auto" className="truncate">
                {placeName(place, places)}
              </span>
            </Label>
          </li>
        ))}
      </ul>
      <div className="flex gap-2">
        <Button type="submit" size="sm" disabled={chosen.length === 0}>
          Show
        </Button>
        <Button type="button" variant="secondary" size="sm" onClick={onBack}>
          Back to mine
        </Button>
      </div>
    </form>
  )
}
