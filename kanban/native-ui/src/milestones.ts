/** What the person does to a milestone: change it, its place, complete it, open it again, delete it. */

import { iii, type JsonObject, type NodeRef } from '@iii-dev/native-ui'
import { tell } from './actions'
import { kanban } from './api'
import { setView, showColumn, view } from './choices'
import { cut, numbered, plural } from './format'
import type { Milestone } from './overview'
import { readAgain } from './pulse'
import {
  filters,
  load,
  meta,
  milestoneOf,
  milestones,
  OFFLINE,
  online,
  openMilestones,
  setFilters,
  toast,
} from './state'

type What = Parameters<typeof kanban.milestone>[0]

/** Writes, then reads what shows it; `done` says it. Resolves with what the worker answered. */
export async function writeMilestone(what: What, payload: JsonObject, done?: string) {
  if (!online()) throw new Error(OFFLINE)
  try {
    const answer = await kanban.milestone(what, payload)
    if (done) toast(done, 'success')
    return answer
  } finally {
    // What it was asked over may have changed meanwhile: read again when it is refused too.
    await Promise.all([load(true), readAgain()])
  }
}

/** Shows only its tickets, or all of them again. */
export const onlyMilestone = (id: string): void =>
  setFilters({ ...filters(), milestones: filters().milestones.includes(id) ? [] : [id] })

export const showOnBoard = (project: string, id: string): void => {
  setFilters({ ...filters(), projects: [project], milestones: [id] })
  setView('board')
  // Nothing of it is open: by milestone and by person the board has only what is, and a phone shows one column at a time.
  const m = milestoneOf(id)
  const done = meta()?.done
  if (done && m?.counts.total && m.counts.done === m.counts.total) showColumn(done)
  // From the page of a ticket, the board is under it.
  iii.nav.popToRoot()
}

/** A completed milestone keeps what was done: what is still open goes to another one, or to none. */
async function complete(m: Milestone): Promise<void> {
  const name = cut(m.name, 60)
  const left = m.counts.total - m.counts.done
  let to: string | null | undefined
  let goes = m.counts.total ? `${plural(m.counts.done, 'ticket')} done.` : 'It has no tickets.'
  if (left > 0) {
    const others = openMilestones(m.project_id).filter((o) => o.id !== m.id)
    const choice = await iii.ui.actionMenu(null, {
      title: `Complete ${name}`,
      subtitle: `${left === 1 ? '1 ticket is' : `${left} tickets are`} still open. Where ${left === 1 ? 'does it' : 'do they'} go?`,
      actions: [
        ...others.map((o) => ({ label: numbered(o), icon: 'milestone' })),
        { label: 'No milestone', icon: 'circle-dashed' },
      ],
    })
    if (choice < 0) return
    to = others[choice]?.id ?? null
    goes = `${left === 1 ? 'The open ticket goes' : `The ${left} open tickets go`} to ${to ? cut(others[choice].name, 60) : 'no milestone'}, and stay there if you open it again.`
  }
  const ok = await iii.ui.confirm({ title: `Complete ${name}?`, message: goes, confirm: 'Complete' })
  if (ok)
    await writeMilestone(
      'complete',
      { milestone: m.id, ...(to !== undefined && { move_open_to: to }) },
      `${name} is completed`,
    )
}

async function remove(m: Milestone): Promise<void> {
  const { total } = m.counts
  const ok = await iii.ui.confirm({
    title: `Delete ${cut(m.name, 60)}?`,
    message: total
      ? `Its ${plural(total, 'ticket')} ${total === 1 ? 'stays' : 'stay'} in the project, out of this milestone.`
      : 'It has no tickets.',
    confirm: 'Delete',
    destructive: true,
  })
  if (ok) await writeMilestone('delete', { milestone: m.id }, `Deleted ${cut(m.name, 60)}`)
}

/** The long press on a milestone, and its … button. `alone`: with no board under it. */
export const milestoneMenu = (id: string, anchor: NodeRef | null = null, alone = false): Promise<void> =>
  tell(async () => {
    const m = milestoneOf(id)
    if (!m) return
    const all = milestones().filter((o) => o.project_id === m.project_id)
    const put = (word: string, n: number, icon: string): [string, string, () => unknown] => [
      `Move ${word} ${cut(all.find((o) => o.n === n)?.name ?? 'the next one', 30)}`,
      icon,
      () => writeMilestone('update', { milestone: id, order: n }),
    ]
    const items: [label: string, icon: string, run: () => unknown][] = [
      ['Edit…', 'pencil', () => iii.nav.push('milestone', { project: m.project_id, id })],
    ]
    if (view() !== 'board' && !alone)
      items.push(['Show on the board', 'columns-2', () => showOnBoard(m.project_id, id)])
    if (m.n > 1) items.push(put('before', m.n - 1, 'arrow-up'))
    if (m.n < all.length) items.push(put('after', m.n + 1, 'arrow-down'))
    // A completed one is what was done: the worker keeps it until it is open again.
    if (m.state === 'completed')
      items.push([
        'Open again',
        'rotate-ccw',
        () => writeMilestone('reopen', { milestone: id }, `${cut(m.name, 60)} is open again`),
      ])
    else items.push(['Complete…', 'circle-check', () => complete(m)], ['Delete…', 'trash-2', () => remove(m)])
    const choice = await iii.ui.actionMenu(anchor, {
      title: numbered(m),
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[choice]?.[2]()
  })
