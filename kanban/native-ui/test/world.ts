/** The board the worker's own tests draw (`kanban/tests/fixtures`), for the pages that stand on `overview::get`. */
import { readFileSync } from 'node:fs'
import { FakeKanban, type Payload } from './fake'

export const fixture = (name: string): Payload =>
  JSON.parse(readFileSync(new URL(`../../tests/fixtures/${name}.json`, import.meta.url), 'utf8'))
const [BOARD, ALL, ONE] = ['board', 'overview', 'overview-project'].map(fixture)
export const NOW: number = ALL.now
const DAY = 86_400_000

export const overviewOf = (project?: string): Payload => structuredClone(project === 'webhooks' ? ONE : ALL)

/** The worker's answer for one project, or for all of them. `change` edits it before it goes. */
function answerFor(f: FakeKanban, change: (o: Payload) => void) {
  return (p: Payload): Payload => {
    const o = overviewOf(p.project)
    if (p.project) {
      const its = (row: Payload) => row.project_id === p.project
      o.projects = o.projects.filter((row: Payload) => row.id === p.project)
      for (const key of ['for_you', 'working', 'recent']) o[key] = o[key].filter(its)
    }
    // The milestones as they are now, their tickets as they were.
    for (const row of o.projects) {
      const was = new Map<string, Payload>(row.milestones.map((m: Payload) => [m.id, m]))
      row.milestones = f.stepsOf(row.id).map((m) => ({ tickets: [], ...was.get(m.id), ...m }))
      for (const m of row.milestones)
        for (const t of m.tickets) {
          const after = f.ties ? f.tied(f.get(t.id)?.after_ids ?? []) : []
          if (after.length) t.after = after
          else delete t.after
        }
    }
    for (const row of o.projects) {
      const now = f.rules[row.id]?.reduce((all, r) => all + r.max, 0) ?? row.agents.limit
      const agents = p.agents ?? now
      if (agents === row.agents.limit) continue
      // Each agent more is two days less, tried or there: the pace was made by as many as the board began with.
      const off = row.state.days - 2 * (agents - row.agents.limit)
      row.agents.limit = agents
      row.lands.at = row.due + off * DAY
      row.state = { ...row.state, code: off > 0 ? 'late' : off < 0 ? 'early' : 'on_time', days: Math.abs(off) }
    }
    change(o)
    return o
  }
}

/** Five projects, four things that wait, five agents at work. */
export function programme(change: (o: Payload) => void = () => {}): FakeKanban {
  const f = new FakeKanban()
  f.agents = [
    { id: 'backend-engineer', name: 'Backend Engineer', color: 'blue' },
    { id: 'frontend-engineer', name: 'Frontend Engineer', color: 'teal' },
    { id: 'qa-engineer', name: 'QA Engineer', color: 'purple' },
  ]
  f.projects = BOARD.projects.map((p: Payload) => ({ ...p, archived_at: null }))
  f.releases = []
  f.milestones = structuredClone(BOARD.milestones)
  f.columns = BOARD.columns.map(({ tickets, total, ...column }: Payload) => column)
  // What a ticket comes after is told as it is when it is asked for.
  for (const c of BOARD.columns) for (const { after, ...t } of c.tickets) f.add(structuredClone(t))
  f.rules.webhooks = [
    { agent: 'backend-engineer', max: 3 },
    { agent: 'qa-engineer', max: 1 },
  ]
  f.overview = answerFor(f, change)
  return f
}
