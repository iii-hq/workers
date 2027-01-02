// From T3 Code (MIT), see ade/NOTICE.
import { Check, Pencil } from '@iii-workers/icons'
import { useQuery } from '@tanstack/react-query'
import { type KeyboardEvent, type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { callWorker, problemOf } from '../api/calls'
import { Hint } from '../list/hint'
import { LabelChip, PersonAvatar } from '../list/presentation'
import type { ChoicesAnswer, ChoicesRequest, ItemAction } from '../types'
import { Also } from './Also'
import { PeopleGhost } from './Ghosts'
import { useItemActions } from './item-actions'

export type Choice = ChoicesAnswer['choices'][number]

const NOTHING: Record<ChoicesRequest['field'], string> = {
  author: 'Nobody to choose from.',
  assignee: 'Nobody to choose from.',
  reviewer: 'Nobody to choose from.',
  label: 'There are no labels here.',
  milestone: 'There are no milestones here.',
}

function useChoices(
  field: ChoicesRequest['field'],
  open: boolean,
  search: string,
) {
  const { worker, answer } = useItemActions()
  const { id, kind } = answer.item
  const [settled, setSettled] = useState('')
  useEffect(() => {
    const timer = setTimeout(() => setSettled(search.trim()), 300)
    return () => clearTimeout(timer)
  }, [search])
  const read = (words: string) => ({
    queryKey: ['items', 'choices', worker, id, field, words],
    queryFn: () => {
      const request: ChoicesRequest = {
        kind,
        field,
        id,
        ...(words ? { search: words } : {}),
      }
      return callWorker<ChoicesAnswer>(worker, 'choices', request)
    },
    staleTime: 60_000,
    retry: false,
  })
  const all = useQuery({ ...read(''), enabled: open })
  // Past the first ones the service is asked: what is here can't answer.
  const more = all.data?.more === true && settled !== ''
  const found = useQuery({ ...read(settled), enabled: open && more })
  return { all, found: more ? found : null }
}

/** T3's picker: search, and ticks that stay open for the next one. */
export function ChoicePicker({
  label,
  field,
  icon = <Pencil />,
  action,
  held = [],
  isPicked,
  onPick,
  onOpenChange,
}: {
  label: string
  field: ChoicesRequest['field']
  icon?: ReactNode
  /** What picking does; not where the choice is one field of a dialog. */
  action?: ItemAction
  /** Set already, and there also when the names can't be read. */
  held?: readonly Choice[]
  isPicked: (choice: Choice) => boolean
  onPick: (choice: Choice) => void
  onOpenChange?: (open: boolean) => void
}) {
  const { busy } = useItemActions()
  const blocked = action?.blocked
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const { all, found } = useChoices(field, open, search)

  const trigger = (
    <Button
      size="icon-xs"
      variant="quiet"
      aria-label={label}
      aria-disabled={blocked ? true : undefined}
      aria-description={blocked?.why}
      disabled={!!busy}
    >
      {icon}
    </Button>
  )
  if (blocked) return <Hint label={blocked.why}>{trigger}</Hint>

  const words = search.trim().toLowerCase()
  const known = new Map(held.map((choice) => [choice.id, choice]))
  for (const choice of all.data?.choices ?? []) known.set(choice.id, choice)
  const near = [...known.values()].filter(({ id, name }) =>
    `${name} ${id}`.toLowerCase().includes(words),
  )
  const shown = found?.data?.choices ?? near
  const error = found?.error ?? all.error
  const problems = [
    ...(error ? [problemOf(error)] : []),
    ...((found?.data ?? all.data)?.problems ?? []),
  ]

  const move = (event: KeyboardEvent<HTMLElement>) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
    if (!step) return
    const stops = [
      ...event.currentTarget.querySelectorAll<HTMLElement>(
        'input, [data-choice]',
      ),
    ]
    const at = stops.indexOf(document.activeElement as HTMLElement)
    event.preventDefault()
    stops[at + step]?.focus()
  }

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (next) setSearch('')
        onOpenChange?.(next)
      }}
    >
      <PopoverTrigger render={trigger} />
      <PopoverContent align="start" aria-label={label} onKeyDown={move}>
        <SearchField
          aria-label={`Search: ${label}`}
          placeholder="Search"
          value={search}
          onChange={setSearch}
        />
        <div className="-mx-1 max-h-72 overflow-y-auto">
          {all.isLoading || found?.isLoading ? <PeopleGhost /> : null}
          {shown.map((choice) => {
            const picked = isPicked(choice)
            return (
              <Pressable
                key={choice.id}
                data-choice
                aria-pressed={picked}
                onClick={() => onPick(choice)}
                className="flex w-full min-w-0 items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-surface-hover focus-visible:bg-surface-hover"
              >
                {field === 'label' ? (
                  <LabelChip label={choice} />
                ) : (
                  <>
                    {field === 'milestone' ? null : (
                      <PersonAvatar person={choice} />
                    )}
                    <span dir="auto" className="min-w-0 truncate">
                      {choice.name}
                    </span>
                  </>
                )}
                {picked ? <Check className="ml-auto size-4 shrink-0" /> : null}
              </Pressable>
            )
          })}
          {problems.map((problem) => (
            <p
              key={problem.code + problem.message}
              role="alert"
              className="px-2 py-1.5 text-xs text-alert"
            >
              The names couldn't be read. {problem.message}
            </p>
          ))}
          {all.data && shown.length === 0 && problems.length === 0 ? (
            <p className="px-2 py-1.5 text-xs text-ink-faint">
              {words ? 'Nothing matches that.' : NOTHING[field]}
            </p>
          ) : null}
          {(found?.data ?? all.data)?.more ? (
            <p className="px-2 py-1.5 text-xs text-ink-faint">
              There are more. Search to find them.
            </p>
          ) : null}
        </div>
        <Also action={action} className="px-1" />
      </PopoverContent>
    </Popover>
  )
}
