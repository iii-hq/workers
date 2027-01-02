// From T3 Code (MIT), see ade/NOTICE.
import { type ReactNode, useState } from 'react'
import type { ChoicesRequest, Need } from '../types'
import { findAction } from './allowed-actions'
import { type Choice, ChoicePicker } from './ChoicePicker'
import { useItemActions } from './item-actions'

const takesAway = ({ removes }: Need) => !!removes

const FIELDS: Record<string, ChoicesRequest['field']> = {
  labels: 'label',
  assignees: 'assignee',
  reviewers: 'reviewer',
}

/**
 * Labels, assignees or reviewers. Closing it sends what was added and what
 * was taken away, never the whole list: somebody else may be changing it too.
 */
export function SetPicker({
  name,
  label,
  icon,
  held,
}: {
  name: 'labels' | 'assignees' | 'reviewers'
  label: string
  icon: ReactNode
  held: readonly Choice[]
}) {
  const { answer, save } = useItemActions()
  const [picks, setPicks] = useState<ReadonlyMap<string, boolean>>(new Map())
  const action = findAction(answer.can, name)
  if (!action) return null
  const add = action.needs?.find((need) => !takesAway(need))
  const remove = action.needs?.find(takesAway)
  // One person only: another one takes their place, and nobody is an action of
  // its own.
  const isOne = add?.of === 'person'
  const nobody = isOne
    ? answer.can.find((one) => one.action === name && !one.needs?.length)
    : undefined
  const has = (id: string) => held.some((one) => one.id === id)
  const isPicked = ({ id }: Choice) =>
    picks.get(id) ?? (has(id) && !(isOne && picks.size > 0))

  const send = () => {
    const changed = [...picks].filter(([id, picked]) => picked !== has(id))
    const ids = (picked: boolean) =>
      changed.filter((one) => one[1] === picked).map(([id]) => id)
    const added = ids(true)
    const removed = ids(false)
    setPicks(new Map())
    if (changed.length === 0) return
    const then = isOne && added.length === 0 ? nobody : action
    if (!then) return
    const extra = {
      ...(add && added.length > 0
        ? { [add.field]: isOne ? added[0] : added }
        : {}),
      ...(remove && removed.length > 0 ? { [remove.field]: removed } : {}),
    }
    const clear = () => setPicks(new Map())
    void save(then, extra, undefined, clear).then((outcome) => {
      // Still chosen when somebody looks again, instead of chosen anew.
      if (!outcome || outcome.became === 'refused') setPicks(picks)
    })
  }
  return (
    <ChoicePicker
      label={label}
      field={FIELDS[name]}
      icon={icon}
      action={action}
      held={held}
      isPicked={isPicked}
      onPick={(choice) => {
        const next = !isPicked(choice)
        if (!next && has(choice.id) && !remove && !nobody) return
        setPicks(new Map(isOne ? [] : picks).set(choice.id, next))
      }}
      onOpenChange={(open) => {
        if (!open) send()
      }}
    />
  )
}

/** One milestone, or none. */
export function MilestonePicker() {
  const { answer, save } = useItemActions()
  const held = answer.milestone
  const [pick, setPick] = useState<string | null | undefined>()
  const action = findAction(answer.can, 'milestone')
  if (!action) return null
  const set = action.needs?.find((need) => !takesAway(need))
  const remove = action.needs?.find(takesAway)
  const picked = pick === undefined ? (held?.id ?? null) : pick
  return (
    <ChoicePicker
      label="Change the milestone"
      field="milestone"
      action={action}
      held={held ? [{ id: held.id, name: held.title }] : []}
      isPicked={({ id }) => id === picked}
      onPick={({ id }) => {
        if (id !== picked) setPick(id)
        else if (remove) setPick(null)
      }}
      onOpenChange={(open) => {
        if (open) return
        setPick(undefined)
        if (picked === (held?.id ?? null)) return
        const field = picked ? set?.field : remove?.field
        if (field) void save(action, { [field]: picked ?? true })
      }}
    />
  )
}
