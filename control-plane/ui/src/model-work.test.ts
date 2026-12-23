import { describe, expect, it } from 'vitest'
import running from '../../tests/fixtures/running.json'
import { buildTree, rowActions } from './model'
import {
  bulkCounts,
  countsAsRunning,
  offersAssign,
  placeClosed,
  columnsFor,
  columnsTemplate,
  filterActive,
  filterWork,
  nextRun,
  flagsOf,
  flatColumns,
  flattenRows,
  groupSiblings,
  menuItems,
  NO_FILTERS,
  noMatch,
  pathText,
  quickActions,
  rowKindOf,
  rowKindWord,
  rowTitle,
  sortRows,
  startedByCell,
  startsOpen,
  statusOf,
  workGroups,
} from './model-work'
import type { ActivitySummary, AttentionItem, Heavy } from './types'

function act(over: Partial<ActivitySummary>): ActivitySummary {
  return {
    id: 'a', kind: 'agent.session', label: 'Agent session', name: 'n', provider: 'harness', project_id: 'p', parent_id: null, root_id: null,
    owner: null, management: 'managed', desired_state: 'running', observed_state: 'running', health: 'ok', reason: null, capabilities: ['pause', 'stop'],
    started_at: 1, finished_at: null, cpu_percent: null, rss_bytes: null, ports: null, attention_count: 0, cp_rev: 1, ...over,
  }
}
function item(over: Partial<AttentionItem>): AttentionItem {
  return { id: 'i', activity_id: 'a', project_id: 'p', source: 's', kind: 'approval', severity: 'warning', title: null, description: null, actions: [], state: 'open', created_at: 1, ...over }
}
const ctx = { orphan: false, heavy: null, waitsOn: null, terminalWaits: false, noAgent: false, now: 10 * 60000 } as const

describe('kinds', () => {
  it('tells every row of work-B §5.4', () => {
    const agent = act({ id: 'g' })
    expect(rowKindOf(agent, null)).toBe('agent')
    expect(rowKindOf(act({ parent_id: 'g' }), agent)).toBe('subagent')
    expect(rowKindOf(act({ kind: 'workflow.run' }), null)).toBe('workflow')
    expect(rowKindOf(act({ kind: 'workflow.node' }), null)).toBe('step')
    expect(rowKindOf(act({ kind: 'shell.job' }), null)).toBe('shell')
    expect(rowKindOf(act({ kind: 'shell.job', ports: [3000] }), null)).toBe('devserver')
    expect(rowKindOf(act({ kind: 'browser.session' }), null)).toBe('browser')
    expect(rowKindOf(act({ kind: 'schedule.task' }), null)).toBe('schedule')
    expect(rowKindOf(act({ kind: 'cron.job', provider: 'cron' }), null)).toBe('schedule')
    expect(rowKindOf(act({ kind: 'worker.instance' }), null)).toBe('worker')
    expect(rowKindOf(act({ kind: 'ticket' }), null)).toBe('ticket')
    expect(rowKindOf(act({ kind: 'terminal.agent' }), null)).toBe('terminal')
    expect(rowKindWord('shell')).toBe('Shell job')
    expect(rowKindWord('subagent')).toBe('Subagent')
  })
})

const heavyOf = (id: string): Heavy => ({ activity_id: id, name: id, kind: 'shell.job', project_id: null, why: 'cpu', cpu_percent: 100, rss_bytes: 1, capabilities: ['stop'] })

describe('status', () => {
  it('reads the states of §5.5', () => {
    expect(statusOf(act({ observed_state: 'pending', queue_position: 2 }), 'agent', ctx)).toMatchObject({ word: 'Queued', hollow: true, detail: 'waits for a slot · 2' })
    expect(statusOf(act({ observed_state: 'waiting' }), 'agent', { ...ctx, waitsOn: 'approval' })).toMatchObject({ word: 'Waits for your OK', dot: 'warn', pulse: true })
    expect(statusOf(act({ observed_state: 'waiting' }), 'agent', { ...ctx, waitsOn: 'question' }).word).toBe('Waits for your answer')
    expect(statusOf(act({ observed_state: 'failed' }), 'shell', ctx).dot).toBe('alert')
    expect(statusOf(act({ observed_state: 'unknown' }), 'agent', ctx)).toMatchObject({ word: "Can't see it", hollow: true })
    expect(statusOf(act({ management: 'observed' }), 'agent', ctx)).toMatchObject({ word: 'Running', detail: 'observed', dot: 'accent' })
    expect(statusOf(act({ kind: 'shell.job', ports: [3000], used_by_count: 2 }), 'devserver', ctx)).toMatchObject({ word: 'Listening', detail: 'used by 2' })
    expect(statusOf(act({ kind: 'shell.job' }), 'shell', { ...ctx, heavy: heavyOf('j') }).word).toBe('Using a lot of CPU')
    expect(statusOf(act({ kind: 'shell.job' }), 'shell', { ...ctx, heavy: { ...heavyOf('j'), why: 'memory' } }).word).toBe('Using a lot of memory')
    expect(statusOf(act({}), 'agent', { ...ctx, orphan: true })).toMatchObject({ word: 'Orphan', detail: 'session ended' })
    expect(statusOf(act({ kind: 'schedule.task', next_run_at: 40 * 60000 }), 'schedule', ctx).detail).toBe('next run in 30 min')
  })

  it('keeps amber for what waits for the person (A4)', () => {
    const amber = (over: Partial<ActivitySummary>, kind: Parameters<typeof statusOf>[1] = 'agent') => statusOf(act(over), kind, ctx).dot === 'warn'
    expect(statusOf(act({ observed_state: 'waiting' }), 'agent', ctx)).toMatchObject({ word: 'Idle', dot: 'ghost', hollow: true })
    expect(statusOf(act({ observed_state: 'waiting' }), 'workflow', ctx)).toMatchObject({ word: 'Waiting', dot: 'ghost' })
    expect(statusOf(act({ reason: 'idle' }), 'agent', ctx)).toMatchObject({ word: 'Idle', hollow: true })
    expect(amber({ observed_state: 'paused' })).toBe(false)
    expect(amber({ observed_state: 'stopping' })).toBe(false)
    expect(amber({ kind: 'ticket', observed_state: 'running', attributes: { column: 'In review' } }, 'ticket')).toBe(false)
    expect(amber({ observed_state: 'waiting', attention_count: 1 })).toBe(true)
    expect(statusOf(act({ kind: 'message.thread' }), 'message', ctx).word).toBe('Answered')
  })

  it('shows tickets by column and terminal agents by what they do', () => {
    expect(statusOf(act({ kind: 'ticket', observed_state: 'pending' }), 'ticket', { ...ctx, noAgent: true })).toMatchObject({ word: 'To do', detail: 'No agent yet', hollow: true })
    expect(statusOf(act({ kind: 'ticket', observed_state: 'running' }), 'ticket', ctx).word).toBe('In progress')
    expect(statusOf(act({ kind: 'terminal.agent' }), 'terminal', ctx)).toMatchObject({ word: 'Running', detail: 'in a terminal' })
    expect(statusOf(act({ kind: 'terminal.agent' }), 'terminal', { ...ctx, terminalWaits: true })).toMatchObject({ word: 'Waits for you', detail: 'in the terminal', pulse: true })
  })
})

describe('the name of a row (A3)', () => {
  it('is what the person called it, with the kind only as the icon', () => {
    expect(rowTitle(act({ name: 'Fix the release step' }), 'agent')).toEqual({ name: 'Fix the release step', sub: null, mono: false })
    expect(rowTitle(act({ kind: 'ticket', name: 'KAN-9 · New checkout' }), 'ticket')).toMatchObject({ name: 'New checkout', sub: 'KAN-9' })
    expect(rowTitle(act({ kind: 'shell.job', name: 'pnpm dev' }), 'devserver').mono).toBe(true)
    expect(rowTitle(act({ name: '' }), 'agent').name).toBe('Agent session')
  })
})

describe('the columns of a list (A3)', () => {
  it('draws CPU and Memory only when some row has a value', () => {
    expect(columnsFor([act({})], false)).toEqual(['name', 'status', 'by', 'age', 'act'])
    expect(columnsFor([act({}), act({ cpu_percent: 0 })], false)).toEqual(['name', 'status', 'by', 'cpu', 'age', 'act'])
    expect(columnsFor([act({ cpu_percent: 3, rss_bytes: 1 })], false)).toContain('mem')
    expect(columnsFor([act({ cpu_percent: 3, rss_bytes: 1 })], true)).toEqual(['name', 'status', 'cpu', 'act'])
    expect(columnsTemplate(['name', 'status', 'act'], true)).toBe('minmax(0, 1fr) 172px 32px')
  })
})

describe('started by and actions', () => {
  it('shows the origin of a root and the parent of a child', () => {
    expect(startedByCell(act({ started_from: 'slack' }), null, 'agent')?.word).toBe('Slack')
    const ticket = act({ id: 't', kind: 'ticket', name: 'KAN-9 · x' })
    expect(startedByCell(act({ parent_id: 't' }), ticket, 'agent')?.word).toBe('KAN-9')
    const wf = act({ id: 'w', kind: 'workflow.run', label: 'Workflow run', name: 'Release' })
    expect(startedByCell(act({ kind: 'shell.job', parent_id: 'w' }), wf, 'shell')?.word).toBe('Release')
    expect(startedByCell(act({ parent_id: 'gone' }), null, 'shell')?.ended).toBe(true)
    expect(startedByCell(act({ management: 'observed' }), null, 'agent')?.word).toBe('Seen by iii')
    expect(startedByCell(act({ kind: 'terminal.agent', management: 'observed' }), null, 'terminal')?.word).toBe('Terminal')
    expect(startedByCell(act({}), null, 'agent')).toBeNull()
  })

  it('gives a terminal agent Open pane and the controls its capabilities carry, and an agentless ticket Assign', () => {
    const bare = act({ kind: 'terminal.agent', management: 'observed', capabilities: [] })
    expect(quickActions(bare, 'terminal', { noAgent: false, orphan: false }).map((q) => q.id)).toEqual(['open_pane'])
    const term = act({ kind: 'terminal.agent', management: 'observed', capabilities: ['stop', 'message'] })
    expect(quickActions(term, 'terminal', { noAgent: false, orphan: false }).map((q) => q.id)).toEqual(['open_pane', 'stop'])
    const menu = menuItems(term, 'terminal', { orphan: false, fromCloud: false, noAgent: false })
    expect(menu.map((m) => m.id)).toEqual(['open_pane', 'details', 'stop', 'ask', 'message'])
    const ticket = act({ kind: 'ticket', capabilities: ['delegate'] })
    expect(quickActions(ticket, 'ticket', { noAgent: true, orphan: false }).map((q) => q.id)).toEqual(['open_ticket', 'assign'])
    expect(quickActions(ticket, 'ticket', { noAgent: false, orphan: false }).map((q) => q.id)).toEqual(['open_ticket'])
  })

  it('offers Message only to agents that take it, and nothing to observed work but Adopt', () => {
    const takes = act({ capabilities: ['pause', 'stop', 'message'] })
    expect(menuItems(takes, 'agent', { orphan: false, fromCloud: false, noAgent: false }).map((m) => m.id)).toEqual(['details', 'session', 'pause', 'stop', 'ask', 'message', 'chat'])
    const seen = act({ kind: 'shell.job', management: 'observed', capabilities: ['stop'] })
    expect(quickActions(seen, 'shell', { noAgent: false, orphan: false })).toEqual([])
    expect(menuItems(seen, 'shell', { orphan: false, fromCloud: false, noAgent: false }).map((m) => m.id)).toContain('adopt')
    expect(quickActions(act({ observed_state: 'failed', capabilities: ['restart'] }), 'shell', { noAgent: false, orphan: false }).map((q) => q.id)).toEqual(['restart'])
  })
})

describe('a saved schedule of the cron (A20)', () => {
  const schedule = (over: Partial<ActivitySummary>) =>
    act({ id: 's', kind: 'schedule', label: 'Scheduled task', provider: 'cron', name: 'Back up Postgres', ...over })
  const waits = schedule({ observed_state: 'waiting', capabilities: ['pause', 'run', 'stop'] })
  const paused = schedule({ observed_state: 'paused', reason: 'paused', capabilities: ['resume', 'run', 'stop'] })
  const ended = schedule({ observed_state: 'completed', reason: 'ended', capabilities: [] })
  const row = { noAgent: false, orphan: false }
  const menu = { orphan: false, fromCloud: false, noAgent: false }

  it('offers Run now in the row, in its menu and in its detail, beside Pause and Stop (D-36)', () => {
    expect(rowKindOf(waits, null)).toBe('schedule')
    expect(quickActions(waits, 'schedule', row).map((q) => q.id)).toEqual(['run_now', 'pause'])
    expect(menuItems(waits, 'schedule', menu).map((m) => m.id)).toEqual(['details', 'run_now', 'pause', 'stop', 'ask'])
    expect(rowActions(waits)).toEqual(['run', 'pause', 'stop'])
  })

  it('offers Resume and Stop once paused, and nothing once it ended', () => {
    expect(quickActions(paused, 'schedule', row).map((q) => q.id)).toEqual(['resume', 'stop'])
    expect(menuItems(paused, 'schedule', menu).map((m) => m.id)).toEqual(['details', 'run_now', 'resume', 'stop', 'ask'])
    expect(rowActions(paused)).toEqual(['run', 'resume', 'stop'])
    expect(quickActions(ended, 'schedule', row)).toEqual([])
    expect(rowActions(ended)).toEqual([])
  })
})

describe('grouping', () => {
  it('folds what finished inside each project and leaves schedules to their lens, needs first then CPU', () => {
    const a1 = act({ id: '1', project_id: 'A', cpu_percent: 5 })
    const b1 = act({ id: '2', project_id: 'B', cpu_percent: 50 })
    const c1 = act({ id: '3', project_id: 'C', cpu_percent: 1 })
    const sched = act({ id: '4', project_id: 'A', kind: 'schedule.task' })
    const done = act({ id: '5', project_id: 'A', observed_state: 'completed', finished_at: 5 })
    const w = act({ id: '6', kind: 'worker.instance', project_id: null })
    const loose = act({ id: '7', project_id: null })
    const g = workGroups([a1, b1, c1, sched, w, loose], [done], [{ id: 'A', name: 'Alpha', active_count: 0, attention_count: 0 }, { id: 'C', name: 'Gamma', active_count: 0, attention_count: 1 }], [item({ project_id: 'C', waits: true }), item({ id: 'o', kind: 'orphan', project_id: 'B', waits: false })])
    expect(g.projects.map((p) => p.title)).toEqual(['Gamma', 'B', 'Alpha'])
    // A job with no owner is stuck: it waits for nobody.
    expect(g.projects.map((p) => p.needYou)).toEqual([1, 0, 0])
    const alpha = g.projects.find((p) => p.title === 'Alpha')!
    expect(alpha.finished).toHaveLength(1)
    expect(alpha.rowCount).toBe(1)
    expect(g.other?.title).toBe('Other work')
    expect(g.workers).toHaveLength(1)
  })

  it('follows the order of the strip above it', () => {
    const rows = ['A', 'B', 'C'].map((id, i) => act({ id, project_id: id, cpu_percent: 10 - i }))
    expect(workGroups(rows, [], [], [], ['C', 'A']).projects.map((p) => p.title)).toEqual(['C', 'A', 'B'])
  })

  it('opens projects with needs first in a large tree', () => {
    const g = (needYou: number) => ({ needYou }) as never
    expect(startsOpen(g(0), 5, 3, false)).toBe(true)
    expect(startsOpen(g(0), 5, 8, false)).toBe(false)
    expect(startsOpen(g(1), 5, 8, false)).toBe(true)
    expect(startsOpen(g(0), 5, 8, true)).toBe(true)
  })

  it('groups three same-kind siblings as "Step name × n" and caps first children', () => {
    const run = act({ id: 'r', kind: 'workflow.run', label: 'Workflow run' })
    const steps = Array.from({ length: 4 }, (_, i) => act({ id: `s${i}`, parent_id: 'r', kind: 'workflow.node', label: 'Step', name: 'Build', started_at: i }))
    const roots = buildTree([run, ...steps])
    const items = flattenRows(roots, new Set(), new Set())
    expect(items.map((i) => i.type)).toEqual(['row', 'group'])
    const group = items[1]
    expect(group?.type === 'group' && group.entry.nodes).toHaveLength(4)
    const opened = flattenRows(roots, new Set(), new Set(), new Set(['r|step:Build']))
    expect(opened.filter((i) => i.type === 'row')).toHaveLength(5)
    const many = Array.from({ length: 12 }, (_, i) => act({ id: `m${i}`, parent_id: 'r', kind: 'shell.job', name: `Job ${i}`, started_at: i }))
    const capped = flattenRows(buildTree([run, ...many]), new Set(), new Set())
    expect(capped.filter((i) => i.type === 'row')).toHaveLength(9)
    expect(capped[capped.length - 1]).toMatchObject({ type: 'more', count: 4 })
    expect(flattenRows(buildTree([run, ...many]), new Set(), new Set(['r'])).filter((i) => i.type === 'row')).toHaveLength(13)
    expect(groupSiblings([], null, new Set())).toEqual([])
  })

  it('draws tee, elbow and continuing lines', () => {
    const root = act({ id: 'r' })
    const kids = [act({ id: 'k1', parent_id: 'r', started_at: 1 }), act({ id: 'k2', parent_id: 'r', started_at: 2 })]
    const rows = flattenRows(buildTree([root, ...kids]), new Set(), new Set())
    expect(rows.map((r) => (r.type === 'row' ? r.last : null))).toEqual([true, false, true])
    expect(rows[1]?.guides).toEqual(['blank'])
  })
})

describe('sort, paths and filters', () => {
  it('sorts flat views and writes the path', () => {
    const rows = [act({ id: 'a', name: 'b', cpu_percent: 10, started_at: 1 }), act({ id: 'c', name: 'a', cpu_percent: 50, started_at: 3 })]
    expect(sortRows(rows, 'cpu').map((r) => r.id)).toEqual(['c', 'a'])
    expect(sortRows(rows, 'newest').map((r) => r.id)).toEqual(['c', 'a'])
    expect(sortRows(rows, 'name').map((r) => r.id)).toEqual(['c', 'a'])
    // By CPU, a heavy tree counts as a whole, a worker can be the first, and what has no reading is left out.
    const worker = act({ id: 'wk', kind: 'worker.instance', name: 'orders', cpu_percent: 30 })
    const thread = act({ id: 't', kind: 'message.thread', cpu_percent: null })
    expect(sortRows([...rows, worker, thread], 'cpu', (a) => (a.id === 'a' ? 100 : a.cpu_percent)).map((r) => r.id)).toEqual(['a', 'c', 'wk'])
    expect(sortRows([...rows, worker], 'newest').map((r) => r.id)).toEqual(['c', 'a'])
    expect(flatColumns(rows, false)).toEqual(['name', 'where', 'cpu', 'age', 'act'])
    const wf = act({ id: 'w', kind: 'workflow.run', name: 'Release' })
    const step = act({ id: 's', kind: 'workflow.node', name: 'Build', parent_id: 'w' })
    const job = act({ id: 'j', kind: 'shell.job', parent_id: 's' })
    const byId = new Map([wf, step, job].map((a) => [a.id, a]))
    expect(pathText(job, byId, 'Project A')).toBe('Project A › Release › Build')
  })

  it('filters by project, kind and started by, and says why nothing shows', () => {
    const slack = act({ id: 's', started_from: 'slack', project_id: 'A' })
    const mine = act({ id: 'm', started_from: 'console', project_id: 'B', kind: 'shell.job', attention_count: 1 })
    const byId = new Map([slack, mine].map((a) => [a.id, a]))
    const flags = flagsOf([], byId)
    const c = { byId, flags, projectName: (id: string | null) => id }
    expect(filterActive([slack, mine], { ...NO_FILTERS, startedBy: 'slack' }, c)).toEqual([slack])
    expect(filterActive([slack, mine], { ...NO_FILTERS, kind: 'shell' }, c)).toEqual([mine])
    expect(filterActive([slack, mine], { ...NO_FILTERS, project: 'A' }, c)).toEqual([slack])
    expect(filterActive([slack, mine], { ...NO_FILTERS, search: 'b' }, c)).toEqual([mine])
    expect(noMatch({ ...NO_FILTERS, kind: 'shell', project: 'B' }, 'Project B').title).toBe('No shell jobs in Project B')
    expect(noMatch({ ...NO_FILTERS, search: 'zz' }, null).action).toBe('Clear search')
  })

  it('reads flags from attention and counts the bulk buttons', () => {
    const job = act({ id: 'j', kind: 'shell.job', started_from: 'cron' })
    const byId = new Map([job].map((a) => [a.id, a]))
    const flags = flagsOf([item({ kind: 'orphan', activity_id: 'j' }), item({ id: 'x', kind: 'resource_warning', activity_id: 'j' })], byId)
    expect(flags.orphans.has('j')).toBe(true)
    // A budget or idle warning is not heavy: only the control plane's own list is.
    expect(flags.heavy.size).toBe(0)
    expect(flagsOf([], byId, [heavyOf('j')]).heavy.get('j')?.why).toBe('cpu')
    expect(bulkCounts([job], flags, byId)).toEqual({ background: 1, unused: 1 })
    const mine = act({ id: 'g', started_from: 'console' })
    expect(bulkCounts([mine], flags, new Map([[mine.id, mine]])).background).toBe(0)
  })
})

describe('one count of running (A2)', () => {
  const cases = running as unknown as (Partial<ActivitySummary> & { name: string; orphan?: boolean; running: boolean })[]

  it.each(cases)('$name: running is $running, as in control-plane::summary::get', ({ orphan, running, ...row }) => {
    expect(countsAsRunning(act({ ...row, id: 'x' }), new Set(orphan ? ['x'] : []))).toBe(running)
  })

  it('gives the project panel and a folded group the same number', () => {
    const row = (id: string, o: Partial<ActivitySummary> = {}) => act({ id, name: 'Step name', kind: 'shell.job', ...o })
    const rows = [row('r'), row('q', { observed_state: 'pending' }), row('w', { observed_state: 'waiting' }), row('o')]
    const talk = act({ id: 'm', kind: 'message.thread' })
    const orphan = { id: 'i', kind: 'orphan', activity_id: 'o', state: 'open' } as AttentionItem
    const [project] = workGroups([...rows, talk], [], [], [orphan]).projects
    expect(project?.running).toBe(1)
    const [entry] = groupSiblings(buildTree(rows), null, new Set(), new Set(['o']))
    expect(entry).toMatchObject({ type: 'group', running: 1 })
  })
})

describe('a finished row never says it lives (D-6)', () => {
  it('says how a ticket, an observed job and a terminal agent ended', () => {
    const ticket = act({ kind: 'ticket', observed_state: 'completed', finished_at: 5 * 60000 })
    expect(statusOf(ticket, 'ticket', ctx)).toMatchObject({ word: 'Finished', dot: 'ok' })
    // Moved back to Backlog, or left undone by its agent, it did not finish (D-145).
    expect(statusOf({ ...ticket, observed_state: 'stopped', reason: 'moved_back' }, 'ticket', ctx)).toMatchObject({ word: 'Stopped', dot: 'ink' })
    expect(statusOf({ ...ticket, observed_state: 'stopped', reason: 'unfinished', unfinished: true }, 'ticket', ctx)).toMatchObject({ word: 'Unfinished', dot: 'ink' })
    expect(statusOf(act({ observed_state: 'completed', finished_at: 1, unfinished: true }), 'agent', ctx).word).toBe('Unfinished')
    expect(statusOf(act({ kind: 'shell.job', management: 'observed', observed_state: 'completed', finished_at: 1 }), 'shell', ctx).word).toBe('Finished')
    expect(statusOf(act({ kind: 'terminal.agent', observed_state: 'completed', finished_at: 1 }), 'terminal', ctx).word).toBe('Finished')
    expect(statusOf(act({ kind: 'shell.job', management: 'observed' }), 'shell', ctx).word).toBe('Running')
    // A schedule does not finish: somebody removed it (D-85).
    expect(statusOf(act({ kind: 'schedule', observed_state: 'stopped', finished_at: 1 }), 'schedule', ctx).word).toBe('Removed')
  })
})

describe('a terminal agent row (D-5, D-7)', () => {
  it('is Idle and quiet at its prompt, and amber when the provider says it waits', () => {
    const idle = statusOf(act({ kind: 'terminal.agent', reason: 'idle' }), 'terminal', ctx)
    expect(idle).toMatchObject({ word: 'Idle', dot: 'ghost', pulse: false })
    const waits = statusOf(act({ kind: 'terminal.agent', observed_state: 'waiting', reason: 'waiting_in_terminal' }), 'terminal', ctx)
    expect(waits).toMatchObject({ word: 'Waits for you', dot: 'warn', pulse: true })
  })
})

describe('a closed row keeps its place (D-4)', () => {
  it('goes back where it was, not to the end', () => {
    const shown = ['a', 'c']
    expect(placeClosed(shown, [{ at: 1, id: 'b' }]).map((e) => (e.type === 'open' ? e.value : e.value.id))).toEqual(['a', 'b', 'c'])
    expect(placeClosed(shown, [{ at: 0, id: 'x' }, { at: 1, id: 'y' }]).map((e) => (e.type === 'open' ? e.value : e.value.id))).toEqual(['x', 'a', 'y', 'c'])
    expect(placeClosed(shown, [{ at: 9, id: 'z' }]).map((e) => (e.type === 'open' ? e.value : e.value.id))).toEqual(['a', 'c', 'z'])
  })
})

describe('Assign in the status line (D-9)', () => {
  it('shows for a ticket with no agent only', () => {
    expect(offersAssign('ticket', 'No agent yet')).toBe(true)
    expect(offersAssign('ticket', '3 min ago')).toBe(false)
    expect(offersAssign('agent', 'No agent yet')).toBe(false)
  })
})

describe('a saved schedule in the list (D-31, D-32)', () => {
  const schedule = (over: Partial<ActivitySummary>) => act({ id: 's', kind: 'schedule', provider: 'cron', observed_state: 'waiting', next_run_at: 30 * 60000 + 10 * 60000, ...over })

  it('shows who saved it, and Schedule only when nothing says', () => {
    expect(startedByCell(schedule({ started_from: 'console' }), null, 'schedule')).toMatchObject({ glyph: 'you', narrow: 'by you' })
    const parent = act({ id: 'g', name: 'Fix the release step' })
    expect(startedByCell(schedule({ parent_id: 'g' }), parent, 'schedule')).toMatchObject({ glyph: 'parent', word: 'Fix the release step' })
    expect(startedByCell(schedule({}), null, 'schedule')).toMatchObject({ glyph: 'schedule', narrow: 'by Schedule' })
  })

  it('reads Scheduled with the next run while it waits', () => {
    expect(statusOf(schedule({}), 'schedule', ctx)).toMatchObject({ word: 'Scheduled', detail: 'next run in 30 min', hollow: true })
    expect(statusOf(schedule({ observed_state: 'paused' }), 'schedule', ctx).word).toBe('Paused')
  })

  it('counts long waits in hours, then days', () => {
    expect(nextRun({ next_run_at: 5 * 3600000 }, 0)).toBe('next run in 5 h')
    expect(nextRun({ next_run_at: 24 * 3600000 }, 0)).toBe('next run in 1 d')
    expect(nextRun({ next_run_at: 72 * 3600000 }, 0)).toBe('next run in 3 d')
  })
})

describe('the filters reach the Finished fold (D-34)', () => {
  const root = act({ id: 'r', started_from: 'slack', observed_state: 'completed', finished_at: 5 })
  const child = act({ id: 'c', parent_id: 'r', observed_state: 'completed', finished_at: 6 })
  const other = act({ id: 'o', started_from: 'console', observed_state: 'completed', finished_at: 7 })
  const live = act({ id: 'l', started_from: 'console' })
  const fctx = { byId: new Map([[live.id, live]]), flags: { waits: new Set<string>(), terminalWaits: new Set<string>(), orphans: new Set<string>(), heavy: new Set<string>() }, projectName: () => null } as unknown as Parameters<typeof filterWork>[3]

  it('keeps a finished row that matches, and its child follows the root', () => {
    const got = filterWork([live], [root, child, other], { ...NO_FILTERS, startedBy: 'slack' }, fctx)
    expect(got.active).toEqual([])
    expect(got.finished.map((a) => a.id)).toEqual(['r', 'c'])
  })

  it('finds nothing only when neither side matches', () => {
    const got = filterWork([live], [root], { ...NO_FILTERS, startedBy: 'email' }, fctx)
    expect(got.active.length + got.finished.length).toBe(0)
  })
})
