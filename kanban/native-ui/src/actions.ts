/** What the person does to tickets from more than one screen: open, make, assign, move, answer, many at once. */

import { iii, type NodeRef, useContext } from '@iii-dev/native-ui'
import { kanban, type Summary, type Ticket } from './api'
import { quickAnswers } from './asks'
import { allRows } from './board'
import { setLane, setOpened } from './choices'
import { personOf } from './derived'
import { mark, numbered, plural, priorityLabel, shareText, statusLabel } from './format'
import { onward } from './ground'
import { pick, pickAgent } from './pages/pick'
import { every, known, letAgents, OwnProject, trialOf } from './pulse'
import type { TicketRow } from './rows'
import { arrived, type Doubt, doubtOf } from './said'
import { stagesOf } from './stages'
import {
  type BoardMeta,
  filters,
  lanes,
  meta,
  milestoneOf,
  milestones,
  moveTicket,
  nameOf,
  OFFLINE,
  online,
  projectOf,
  projects,
  readable,
  scope,
  setFilters,
  summaryOf,
  switchBoard,
  toast,
  unsure,
  write,
  wrote,
} from './state'
import { answer, asks } from './waiting'

/** Does `work`; what fails is told in words. */
export async function tell(work: () => unknown): Promise<void> {
  try {
    await work()
  } catch (err) {
    toast(readable(err), 'error')
  }
}

/** The number looked up last: another one, or a ticket opened meanwhile, and what is found is no longer wanted. */
let finding = 0
/** Something else was asked for: what is still being looked up is no longer wanted. */
export const stopFinding = (): void => {
  finding++
}
/** The host counts the seconds of a touch, not of a page on its way: a second touch must not open it twice. */
let opening = false
export async function openTicket(key: string, alone = false): Promise<void> {
  if (opening) return
  opening = true
  setTimeout(() => {
    opening = false
  }, 400)
  finding++
  if (!alone) setOpened(key)
  await iii.nav.push('ticket', { key, ...onward(alone) })
}
/** `openTicket` for what the root's pages and a tab's draw alike: from a tab, it stays in the tab. */
export function useOpenTicket(): (key: string) => void {
  const alone = !!useContext(OwnProject)
  return (key) => void openTicket(key, alone)
}

/** Opens a ticket by its key, whether or not the board on screen holds it. */
export const findTicket = (key: string, found: () => void): Promise<void> =>
  tell(async () => {
    if (!online()) return toast(OFFLINE, 'error')
    const mine = ++finding
    const known = await kanban.lookup(key).catch((err: unknown) => {
      if (mine === finding) throw err
      return null
    })
    if (mine !== finding) return
    if (!known) return toast(`There is no ticket ${key}`)
    found()
    void switchBoard(known.board)
    await openTicket(known.key)
  })

export async function newTicket({ status, milestone }: { status?: string; milestone?: string } = {}): Promise<void> {
  const m = meta()
  if (!m) return
  const project = projectOf(scope())
  const result = await iii.nav.push<{ key: string; status: string }>('new', {
    status: status ?? m.defaultStatus,
    ...(project && !project.archived ? { project: project.id, ...(milestone ? { milestone } : {}) } : {}),
  })
  if (!result || typeof result.key !== 'string') return
  if (typeof result.status === 'string') setLane(result.status)
  await openTicket(result.key)
}

// ── The project on screen ───────────────────────────────────────────────────

/** Projects in the header's menu: past these, a page with a search. */
const PROJECTS_SHOWN = 9

export const showProject = (id: string | null) => setFilters({ ...filters(), projects: id === null ? [] : [id] })

/** The projects with something open first, the ones with the most of it before; the runs of the agent kits aside. */
export async function chooseProject(anchor: NodeRef | null): Promise<void> {
  const now = scope()
  const open = (p: { total: number; done: number }) => p.total - p.done
  const live = projects()
    .filter((p) => !p.archived && !p.run)
    .sort((a, b) => Number(open(b) > 0) - Number(open(a) > 0) || open(b) - open(a))
  const runs = projects().filter((p) => !p.archived && p.run)
  const current = projectOf(now)
  const first = live.slice(0, PROJECTS_SHOWN)
  if (current && !first.includes(current)) first.unshift(current)
  const more = live.some((p) => !first.includes(p))
  const choice = await iii.ui.actionMenu(anchor, {
    title: 'Project',
    actions: [
      { label: 'All projects', icon: 'layers', ...mark(!filters().projects.length) },
      ...first.map((p) => ({
        label: p.name,
        icon: 'folder',
        ...mark(p.id === now, open(p) > 0 ? `${open(p)} open` : undefined),
      })),
      ...(more ? [{ label: 'More projects…', icon: 'search' }] : []),
      ...(runs.length ? [{ label: 'Agent runs…', icon: 'bot', hint: String(runs.length) }] : []),
    ],
  })
  if (choice === 0) return showProject(null)
  if (first[choice - 1]) return showProject(first[choice - 1].id)
  if (choice < 0) return
  const picked = await pick(
    more && choice === first.length + 1
      ? { kind: 'project', current: now }
      : { kind: 'project', current: now, runs: true },
  )
  if (picked) showProject(picked.value ?? '')
}

export async function newProject(): Promise<void> {
  const result = await iii.nav.push<{ id: string }>('new-project')
  if (result && typeof result.id === 'string') showProject(result.id)
}

/** Another number of agents at once, once the person has read which rule changes. */
export async function letMoreWork(p: { id: string; name: string }): Promise<void> {
  const trial = trialOf(p.id)
  if (!trial?.change) return
  const { agents, change } = trial
  const rules = change.rules.map((r) => `${nameOf(r.agent)}: ${r.from === r.to ? r.to : `${r.from} to ${r.to}`}`)
  const ok = await iii.ui.confirm({
    title: `${plural(agents, 'agent')} at once on ${p.name}?`,
    message: `The dispatch rules that name it change. ${rules.join('. ')}.`,
    confirm: `Let ${plural(agents, 'agent')} work`,
  })
  if (ok && (await letAgents(p.id, agents, change))) toast(`${p.name}: ${plural(agents, 'agent')} at once`, 'success')
}

// ── One ticket ──────────────────────────────────────────────────────────────

/** The ticket of a row as the board has it now: it may have gone since the touch. */
const live = (id: string) => allRows(lanes()).find((r) => r.id === id)

/** The long press on a card or a row (or a lift released without moving). `extra` goes first. */
export async function ticketMenu(
  item: TicketRow,
  extra?: { label: string; icon: string; run: () => void },
): Promise<void> {
  const m = meta()
  if (!m) return
  const items: { label: string; icon: string; run: (row: Summary) => unknown }[] = [
    ...(extra ? [extra] : []),
    { label: 'Open', icon: 'arrow-right', run: (row) => openTicket(row.key) },
    { label: 'Move to…', icon: 'columns-2', run: moveTo },
    { label: 'Assign…', icon: 'user-plus', run: (row) => assign([row]) },
    { label: 'Priority…', icon: 'signal-high', run: (row) => setPriority([row]) },
    ...(m && live(item.key)?.project_id
      ? [{ label: 'Milestone…', icon: 'milestone', run: (row: Summary) => setMilestone([row]) }]
      : []),
    {
      label: 'Copy key',
      icon: 'copy',
      run: async (row) => {
        await iii.clipboard.writeText(row.key)
        toast(`Copied ${row.key}`)
      },
    },
    {
      label: 'Share',
      icon: 'share-2',
      run: (row) => iii.share({ text: shareText(row.key, row.title), title: row.key }),
    },
  ]
  const choice = await iii.ui.actionMenu(null, {
    title: item.ticketKey,
    subtitle: item.title,
    actions: items.map(({ label, icon }) => ({ label, icon })),
  })
  const row = live(item.key)
  if (row) await tell(() => items[choice]?.run(row))
}

async function moveTo(row: Summary): Promise<void> {
  const column = await chooseColumn(`Move ${row.key} to`, row.status)
  if (!column) return
  const now = live(row.id)
  if (!now) allGone([row])
  else if (column !== now.status) await moveTicket(row.id, column)
}

async function chooseColumn(title: string, current: string | null): Promise<string | null> {
  const columns = meta()?.columns ?? []
  const to = await iii.ui.actionMenu(null, {
    title,
    actions: columns.map((c) => ({ label: c.label, ...mark(c.id === current) })),
  })
  return columns[to]?.id ?? null
}

/** Answers with the option a card shows at `i`. */
export function answerCard(item: TicketRow, i: number): void {
  const ask = asks().get(item.ask ?? '')
  const option = ask && quickAnswers(ask)?.[i]
  // The question went between the drawing and the touch.
  if (!ask || !option) toast('That question is over')
  else void answer(ask, item.ticketKey, [{ header: ask.items[0].header, choice: option.label }], option.label)
}

// ── A ticket that is ready ──────────────────────────────────────────────────

/** The stage of a column. */
const stageOf = (id: string) => {
  const m = meta()
  return m && stagesOf({ columns: m.columns, done: m.done, canceled: m.canceled }).get(id)
}

/**
 * The ticket as the worker has it, right before it is closed or sent back: an agent goes on while the person reads.
 * Null when it is no longer there to be looked at, and why is said.
 */
async function inReview(row: Summary): Promise<Ticket | null> {
  const t = await kanban.ticket(row.id)
  if (!t.deleted_at && stageOf(t.status) === 'review') return t
  write(summaryOf(t))
  toast(
    t.deleted_at
      ? `Nothing changed: ${t.key} was deleted`
      : `Nothing changed: ${t.key} is in ${statusLabel(meta()?.columns ?? [], t.status)} now`,
  )
  return null
}

/** Everything it had to be is met, and the person says so: it is done. */
export async function approve(row: Summary): Promise<void> {
  const done = meta()?.done
  if (!done) return
  const [t, at] = await Promise.all([
    inReview(row),
    kanban.overview(row.project_id, undefined, known(row.project_id ?? every())),
  ])
  if (!t) return
  const { met, total } = t.met
  const asks = t.open_questions > 0
  // The worker doesn't call it ready while somebody works on it.
  const who = at.working.find((w) => w.ticket.id === t.id)?.who
  if (asks || !total || met < total || who) {
    write(summaryOf(t))
    const why = asks
      ? 'it asks you something first'
      : who && total && met === total
        ? `${personOf(who).name} is working on it`
        : `${met} of ${total} is met now`
    return toast(`Nothing changed: ${t.key} isn't ready any more, ${why}`)
  }
  if (await moveTicket(t.id, done, undefined, t.status)) toast(`${t.key} is done`, 'success')
}

/** What was said to send a ticket back, until it went: it is still there on the next try, and isn't said twice. */
const back = new Map<string, { words: string; doubt: Doubt | null }>()
/** The tickets whose words are on their way: a second time would say them twice. */
const goingBack = new Set<string>()

/** Back to the one who worked on it, with what is missing. */
export async function sendBack(row: Summary): Promise<void> {
  const m = meta()
  if (!m) return
  if (goingBack.has(row.id)) return toast(`${row.key} is already going back`)
  const before = back.get(row.id)
  const said = await iii.nav.push<{ text: string }>('text', {
    title: `Send ${row.key} back`,
    initial: before?.words ?? '',
    multiline: true,
    plain: true,
    placeholder: 'What is missing, or what to change',
    save: 'Send it back',
  })
  if (typeof said?.text !== 'string') return
  // The same ticket may have been open twice, beside the board and on a page of its own.
  if (goingBack.has(row.id)) return toast(`${row.key} is already going back`)
  goingBack.add(row.id)
  try {
    await goBack(row, m, said.text.trim())
  } finally {
    goingBack.delete(row.id)
  }
}

async function goBack(row: Summary, m: BoardMeta, words: string): Promise<void> {
  const to = m.columns.find((c) => stageOf(c.id) === 'doing')?.id ?? m.defaultStatus
  const before = back.get(row.id)
  back.set(row.id, { words, doubt: before?.doubt ?? null })
  const t = await inReview(row)
  if (!t) return
  // The words first: whoever takes it again reads them. The ones of the try before may have arrived.
  const there = before?.doubt?.body === words && arrived(t, before.doubt)
  if (words && !there) {
    const doubt = doubtOf(t, words, null)
    try {
      const next = await kanban.comment(t.id, words, null)
      back.set(t.id, { words, doubt })
      wrote(next)
    } catch (err) {
      if (!unsure(err)) throw err
      back.set(t.id, { words, doubt })
      const now = await kanban.ticket(t.id).catch(() => null)
      if (!now || !arrived(now, doubt)) {
        const stays = `${t.key} stays where it is, and your words are kept for the next try`
        return toast(`It isn't known whether your words arrived. ${stays}`, 'error')
      }
    }
  }
  if (!(await moveTicket(t.id, to, undefined, t.status))) return
  back.delete(t.id)
  toast(`${t.key} went back`)
}

/** The same from a card, where the ticket is only a row. */
export const actOn = (item: TicketRow, act: (row: Summary) => Promise<void>): Promise<void> =>
  tell(() => {
    const row = live(item.key)
    return row ? act(row) : toast(`${item.ticketKey} is no longer here`)
  })

// ── Many tickets ────────────────────────────────────────────────────────────

/**
 * A ticket as it is now, or nothing when it is no longer to be changed: one can go while the person is choosing what
 * to do, or while the ones before it are written. Asked right before each write.
 */
export type Still = (id: string) => Summary | undefined

const what = (rows: readonly Summary[]) => (rows.length === 1 ? rows[0].key : plural(rows.length, 'ticket'))

const allGone = (rows: readonly Summary[]) =>
  toast(`Nothing changed: ${what(rows)} ${rows.length === 1 ? 'is' : 'are'} no longer here`)

/**
 * One write after the other; what fails is told once, with the first reason, and the rest goes on. Resolves with the
 * ids of the tickets that took it.
 */
async function each(
  rows: readonly Summary[],
  still: Still,
  done: (rows: readonly Summary[]) => string,
  work: (row: Summary) => Promise<Ticket>,
): Promise<ReadonlySet<string>> {
  const took: Summary[] = []
  let failed = 0
  let why = ''
  if (online()) {
    for (const { id } of rows) {
      const row = still(id)
      if (!row) continue
      try {
        wrote(await work(row))
        took.push(row)
      } catch (err) {
        why ||= `${row.key}: ${readable(err)}`
        failed += 1
      }
    }
    const tried = took.length + failed
    if (failed) toast(tried > 1 ? `${failed} of ${tried} didn't change. ${why}` : `Couldn't save ${why}`, 'error')
    else if (tried) toast(done(took), 'success')
    else allGone(rows)
  } else toast(OFFLINE, 'error')
  return new Set(took.map((row) => row.id))
}

/** The value all of `rows` have, or null. */
const shared = <T>(rows: readonly Summary[], of: (t: Summary) => T): T | null =>
  rows.length && rows.every((r) => of(r) === of(rows[0])) ? of(rows[0]) : null

/** Each of these resolves with the ids of the tickets that are as it was asked now, or null after Back. */
type Many = (rows: readonly Summary[], still?: Still) => Promise<ReadonlySet<string> | null>

export const assign: Many = async (rows, still = live) => {
  const current = shared(rows, (t) => t.assignee ?? '')
  const picked = await pickAgent(current || null)
  if (picked === undefined || (picked ?? '') === current) return null
  const who = picked ? nameOf(picked) : 'nobody'
  return each(
    rows,
    still,
    (took) => `${what(took)} with ${who}`,
    (row) => kanban.update(row.id, { assignee: picked }),
  )
}

export const setPriority: Many = async (rows, still = live) => {
  const priorities = meta()?.priorities ?? []
  const current = shared(rows, (t) => t.priority)
  const choice = await iii.ui.actionMenu(null, {
    title: `Priority of ${what(rows)}`,
    actions: priorities.map((p) => ({ label: priorityLabel(p), ...mark(p === current) })),
  })
  const priority = priorities[choice]
  if (!priority || priority === current) return null
  return each(
    rows,
    still,
    (took) => `${what(took)}: ${priority} priority`,
    (row) => kanban.update(row.id, { priority }),
  )
}

/** Makes a milestone and resolves with its id, or null after Back. */
export async function newMilestone(project: string): Promise<string | null> {
  const made = await iii.nav.push<{ id: string }>('milestone', { project })
  return typeof made?.id === 'string' ? made.id : null
}

/** Puts tickets in a milestone of their project, or takes them out of one: a ticket can be in several. */
export const setMilestone: Many = async (rows, still = live) => {
  const project = shared(rows, (t) => t.project_id ?? '')
  if (!project) {
    toast(project === '' ? 'A milestone is of a project: choose one first' : 'These tickets are of several projects')
    return null
  }
  const inAll = (id: string) => rows.every((t) => t.milestone_ids.includes(id))
  const choices = milestones().filter(
    (m) => m.project_id === project && (m.state !== 'completed' || rows.some((t) => t.milestone_ids.includes(m.id))),
  )
  const some = rows.some((t) => t.milestone_ids.length)
  const choice = await iii.ui.actionMenu(null, {
    title: `Milestones of ${what(rows)}`,
    actions: [
      ...choices.map((m) => ({ label: numbered(m), ...mark(inAll(m.id)) })),
      ...(some ? [{ label: 'No milestone', icon: 'circle-dashed' }] : []),
      { label: 'New milestone…', icon: 'plus' },
    ],
  })
  if (choice < 0) return null
  const picked = choices[choice]?.id ?? (some && choice === choices.length ? '' : await newMilestone(project))
  if (picked === null) return null
  const out = !!picked && inAll(picked)
  const name = milestoneOf(picked)?.name ?? 'the milestone'
  return each(
    rows,
    still,
    (took) => (!picked ? `${what(took)} in no milestone` : `${what(took)} ${out ? 'out of' : 'in'} ${name}`),
    (row) =>
      kanban.update(
        row.id,
        !picked ? { milestones: [] } : out ? { remove_milestones: [picked] } : { add_milestones: [picked] },
      ),
  )
}

export const addLabel: Many = async (rows, still = live) => {
  const picked = await pick({ kind: 'label' })
  const label = picked?.value
  if (!label) return null
  return each(
    rows,
    still,
    (took) => `${what(took)} labelled ${label}`,
    (row) => kanban.update(row.id, { add_labels: [label] }),
  )
}

export const moveMany: Many = async (rows, still = live) => {
  const to = await chooseColumn(
    `Move ${what(rows)} to`,
    shared(rows, (t) => t.status),
  )
  if (!to) return null
  const label = meta()?.columns.find((c) => c.id === to)?.label ?? to
  const there: Summary[] = []
  let tried = 0
  for (const { id } of rows) {
    const row = still(id)
    if (!row) continue
    tried += 1
    // Through each card's own queue: it says by itself why one didn't move.
    if (row.status === to || (await moveTicket(id, to, undefined, row.status))) there.push(row)
  }
  if (!tried) allGone(rows)
  else if (there.length === tried) toast(`${what(there)} in ${label}`, 'success')
  return new Set(there.map((row) => row.id))
}

export const removeMany: Many = async (rows, still = live) => {
  const ok = await iii.ui.confirm({
    title: `Delete ${what(rows)}?`,
    message: 'Off the board, but kept in the board file with the comments: each can be restored from its own page.',
    confirm: 'Delete',
    destructive: true,
  })
  if (!ok) return null
  return each(
    rows,
    still,
    (took) => `Deleted ${what(took)}`,
    (row) => kanban.remove(row.id),
  )
}
