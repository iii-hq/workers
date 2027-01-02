/**
 * The board's lanes: its columns, or the open tickets under each milestone of
 * the project, or with each person. What a lane holds, what a card dropped on
 * it becomes, and which lanes stand folded until they are asked for.
 */

import { createMemo, createRoot, iii } from '@iii-dev/native-ui'
import type { Summary } from './api'
import { FOR_YOU, type Group, group, view } from './choices'
import { forYou, passing, personOf, scene, shownRows } from './derived'
import { milestonesOf } from './filters'
import { cut, numbered } from './format'
import { isShown, ordered } from './look'
import { asideOf } from './stages'
import { changeTicket, meta, milestoneOf, milestones, openMilestones, scope, toast } from './state'

/** A lane: a column's id, `ms:<id>` or `who:<id>`; nothing after the colon is no milestone, or nobody. */
export interface Lane {
  id: string
  label: string
  /** Not the work: it stands folded until it is asked for. */
  aside: boolean
}

/** What the lanes are now: a project without milestones has none to stand under. */
export const grouping = (): Group => (group() === 'milestone' && !openMilestones(scope()).length ? 'state' : group())
export const groupings = (): Group[] =>
  openMilestones(scope()).length ? ['state', 'milestone', 'who'] : ['state', 'who']

const milestoneLane = (id: string) => `ms:${id}`
const personLane = (id: string) => `who:${id}`
/** What a lane stands for: the id after the colon, or null for a lane of another kind. */
export const behind = (lane: string, kind: 'ms' | 'who'): string | null =>
  lane.startsWith(`${kind}:`) ? lane.slice(kind.length + 1) : null

/** Lane id → its tickets. Under milestones and people only what is open, what needs the person first. */
const held = createRoot(() =>
  createMemo((): ReadonlyMap<string, readonly Summary[]> => {
    const by = grouping()
    if (by === 'state' || view() !== 'board') return passing()
    const s = scene()
    const lanes = new Map<string, Summary[]>()
    const put = (lane: string, t: Summary) => {
      const rows = lanes.get(lane)
      if (rows) rows.push(t)
      else lanes.set(lane, [t])
    }
    const open = shownRows().filter((t) => isShown(t, 'open', s))
    for (const t of ordered(open, 'needs', s)) {
      if (by === 'who') put(personLane(t.assignee ?? ''), t)
      else for (const m of milestonesOf(t)) put(milestoneLane(m), t)
    }
    return lanes
  }),
)
export const laneRows = (id: string): readonly Summary[] => (id === FOR_YOU ? forYou() : (held().get(id) ?? []))

export const sameLanes = (a: readonly Lane[], b: readonly Lane[]): boolean =>
  a.length === b.length && a.every((l, i) => l.id === b[i].id && l.label === b[i].label && l.aside === b[i].aside)

/** The lanes in the board's order; what waits for the person is a phone's own (board.tsx). */
export const boardLanes = createRoot(() =>
  createMemo(
    (): Lane[] => {
      const by = grouping()
      if (by === 'milestone')
        return [
          // A completed one too while a ticket of it is open again: it would be nowhere else.
          ...[
            ...openMilestones(scope()),
            ...milestones().filter(
              (m) => m.project_id === scope() && m.state === 'completed' && held().has(milestoneLane(m.id)),
            ),
          ].map((m) => ({
            id: milestoneLane(m.id),
            label: numbered(m),
            aside: false,
          })),
          { id: milestoneLane(''), label: 'No milestone', aside: true },
        ].filter((l) => !l.aside || laneRows(l.id).length)
      if (by === 'who') {
        const rank = (id: string) => (id === 'user' ? 0 : id ? 1 : 2)
        return [...held().keys()]
          .map((lane) => ({ id: behind(lane, 'who') ?? '', lane }))
          .map(({ id, lane }) => ({ id, lane, label: id ? personOf(id).name : 'Nobody yet' }))
          .sort((a, b) => rank(a.id) - rank(b.id) || (a.label < b.label ? -1 : 1))
          .map(({ lane, label }) => ({ id: lane, label, aside: false }))
      }
      const m = meta()
      const asides = m ? asideOf({ columns: m.columns, done: m.done, canceled: m.canceled }) : []
      return scene().columns.map((c) => ({ id: c.id, label: c.label, aside: asides.includes(c.id) }))
    },
    [],
    { equals: sameLanes },
  ),
)

/** A card dropped from one milestone's lane on another's: it leaves the one, and joins the other. */
export async function toMilestone(t: Summary, from: string, to: string): Promise<void> {
  const left = t.milestone_ids.filter((id) => id !== from)
  const after = to && !left.includes(to) ? [...left, to] : left
  const name = (id: string) => cut(milestoneOf(id)?.name ?? 'a milestone that is gone', 40)
  const stays = left.filter((id) => id !== to)
  // It stands under another one too: what a drop does to it can't be seen from here.
  if (from && stays.length) {
    const ok = await iii.ui.confirm({
      title: to ? `Move ${t.key} to ${name(to)}?` : `Take ${t.key} out of ${name(from)}?`,
      message: `It is in ${t.milestone_ids.length} milestones: it leaves ${name(from)} and stays in ${stays.map(name).join(' and ')}.`,
      confirm: to ? 'Move' : 'Take out',
    })
    if (!ok) return
  }
  const ok = await changeTicket(
    t,
    // In the order of the project's milestones, as the worker keeps them.
    { milestone_ids: milestones().flatMap((m) => (after.includes(m.id) ? [m.id] : [])) },
    {
      ...(from && { remove_milestones: [from] }),
      ...(to && !t.milestone_ids.includes(to) && { add_milestones: [to] }),
    },
  )
  if (ok) toast(to ? `${t.key} goes with ${name(to)}` : `${t.key} left ${name(from)}`)
}

export async function toPerson(t: Summary, to: string): Promise<void> {
  if (await changeTicket(t, { assignee: to || null }, { assignee: to || null }))
    toast(
      to ? `${personOf(to).name === 'You' ? 'You have' : `${personOf(to).name} has`} ${t.key}` : `Nobody has ${t.key}`,
    )
}
