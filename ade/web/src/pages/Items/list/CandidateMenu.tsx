// From T3 Code (MIT), see ade/NOTICE.
import { Menu as MenuPrimitive } from '@base-ui/react/menu'
import type { IconComponent } from '@iii-workers/icons'
import { useQueries } from '@tanstack/react-query'
import { type CSSProperties, useState } from 'react'
import {
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@/components/ui/DropdownMenu'
import { callWorker } from '../api/calls'
import type { Asked } from '../api/places'
import type { WorkerSource } from '../api/queries'
import type { ChoicesAnswer, ChoicesRequest, ItemKind } from '../types'
import { abilityNote, MenuSearch, MenuText } from './MenuParts'
import { PersonAvatar } from './presentation'
import type { Choice } from './seen'
import { useSettled } from './use-settled'

const MOST = 50
/** Places a worker looks into for one question. */
const MOST_PLACES = 10

function partsOf(places: readonly string[]): string[][] {
  const count = Math.ceil(places.length / MOST_PLACES)
  return Array.from({ length: count }, (_, at) =>
    places.slice(at * MOST_PLACES, (at + 1) * MOST_PLACES),
  )
}

/**
 * The names a worker knows. One that has no `items::choices` yet fails here,
 * and the names of the loaded rows stand in for it.
 */
function useChoices(
  workers: readonly Asked[],
  request: Omit<ChoicesRequest, 'places'>,
  open: boolean,
) {
  const questions = workers.flatMap(({ worker, places }) =>
    places
      ? partsOf(places).map((part) => ({ worker, places: part }))
      : [{ worker }],
  )
  return useQueries({
    queries: questions.map(({ worker, ...where }) => {
      const question: ChoicesRequest = { ...request, ...where }
      return {
        queryKey: ['items', 'choices', worker, question],
        queryFn: () => callWorker<ChoicesAnswer>(worker, 'choices', question),
        enabled: open,
        staleTime: 5 * 60_000,
        retry: false,
      }
    }),
    combine: (results) => ({
      choices: results.flatMap(({ data }) => data?.choices ?? []),
      more: results.some(({ data }) => data?.more),
      problems: results.flatMap(({ data }) => data?.problems ?? []),
      missing: results.some(({ isError }) => isError),
      isPending: results.some(({ isPending }) => isPending),
    }),
  })
}

function Mark({ choice, field }: { choice: Choice; field: string }) {
  if (field !== 'label') return <PersonAvatar person={choice} />
  return (
    <span
      aria-hidden
      className="size-2 shrink-0 rounded-full bg-(--label)"
      style={
        {
          '--label': choice.color ?? 'var(--color-ink-ghost)',
        } as CSSProperties
      }
    />
  )
}

/** Who or what to filter by, with a search: one person, or several labels. */
export function CandidateMenu({
  kind,
  field,
  needs,
  label,
  Icon,
  chosen,
  several = false,
  seen,
  workers,
  sources,
  onChange,
}: {
  kind: ItemKind
  field: 'author' | 'assignee' | 'reviewer' | 'label'
  /** The filter's own name. */
  needs: string
  label: string
  Icon: IconComponent
  chosen: readonly string[]
  several?: boolean
  /** From the rows loaded so far. */
  seen: readonly Choice[]
  workers: readonly Asked[]
  sources: readonly WorkerSource[]
  onChange: (chosen: string[]) => void
}) {
  const [open, setOpen] = useState(false)
  const [typed, setTyped] = useState('')
  const search = useSettled(typed.trim().slice(0, 100), 300)
  const { choices, more, problems, missing, isPending } = useChoices(
    workers,
    {
      kind,
      field,
      ...(search ? { search } : {}),
    },
    open,
  )
  const { disabled, note } = abilityNote(sources, {
    in: 'filters',
    name: needs,
  })
  const isChosen = ({ id }: Choice) =>
    chosen.some((one) => one.toLowerCase() === id.toLowerCase())

  const known = new Map(
    [...choices, ...(missing ? seen : [])].map((one) => [
      one.id.toLowerCase(),
      one,
    ]),
  )
  const named = [...known.values(), ...seen]
  // `bug` and `BUG` are one, also when both were typed.
  const ids = new Map(chosen.map((id) => [id.toLowerCase(), id]))
  const picked = [...ids].map(
    ([word, id]): Choice =>
      named.find((one) => one.id.toLowerCase() === word) ?? { id, name: id },
  )
  const words = typed.trim().toLowerCase()
  const visible = [
    ...picked,
    ...[...known.values()].filter(
      (one) =>
        !isChosen(one) &&
        `${one.name}\n${one.id}`.toLowerCase().includes(words),
    ),
  ].slice(0, MOST + picked.length)
  const isSettling = isPending || search !== typed.trim().slice(0, 100)

  if (disabled)
    return (
      <DropdownMenuItem disabled>
        <MenuText Icon={Icon} label={label} note={note} />
      </DropdownMenuItem>
    )
  return (
    <MenuPrimitive.FilterProvider
      filter={null}
      value={typed}
      onValueChange={setTyped}
    >
      <DropdownMenuSub open={open} onOpenChange={setOpen}>
        <DropdownMenuSubTrigger>
          <MenuText
            Icon={Icon}
            label={label}
            note={note}
            value={
              picked.length > 1 ? `${picked.length} chosen` : picked[0]?.name
            }
          />
        </DropdownMenuSubTrigger>
        <DropdownMenuSubContent className="w-72">
          <MenuSearch label={`Search: ${label.toLowerCase()}`} />
          <MenuPrimitive.List>
            {visible.map((one) => (
              <DropdownMenuCheckboxItem
                key={one.id.toLowerCase()}
                checked={isChosen(one)}
                closeOnClick={!several}
                onCheckedChange={(on) => {
                  const others = several
                    ? picked.map(({ id }) => id).filter((id) => id !== one.id)
                    : []
                  onChange(on ? [...others, one.id] : others)
                }}
              >
                <Mark choice={one} field={field} />
                <span dir="auto" className="min-w-0 flex-1 truncate">
                  {one.name}
                </span>
                {field !== 'label' && one.name !== one.id ? (
                  <span className="max-w-24 truncate text-xs text-ink-faint">
                    {one.id}
                  </span>
                ) : null}
              </DropdownMenuCheckboxItem>
            ))}
          </MenuPrimitive.List>
          <div role="status" className="px-1.5 text-xs text-ink-faint">
            {isSettling ? <p className="py-1">Looking…</p> : null}
            {!isSettling && visible.length === 0 ? (
              <p className="py-1">Nobody and nothing by this name</p>
            ) : null}
            {missing ? <p className="py-1">From the rows loaded</p> : null}
            {more ? (
              <p className="py-1">There are more: search for them</p>
            ) : null}
            {problems.map(({ message, place }) => (
              <p key={`${place}\n${message}`} className="py-1">
                {message}
              </p>
            ))}
          </div>
        </DropdownMenuSubContent>
      </DropdownMenuSub>
    </MenuPrimitive.FilterProvider>
  )
}
