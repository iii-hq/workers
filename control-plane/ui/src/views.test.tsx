// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactElement, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const opened = vi.hoisted(() => [] as (string | null)[])
vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const button = ({ variant: _v, size: _s, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: string; size?: string }) => <button {...p} />
  const empty = ({ title, description, action }: { title: string; description: string; action?: { label: string; onClick: () => void } }) => (
    <p>
      {`${title}. ${description}`}
      {action && <button onClick={action.onClick}>{action.label}</button>}
    </p>
  )
  const settings = ({ configurationId }: { configurationId: string | null }) => {
    if (configurationId) opened.push(configurationId)
    return null
  }
  return { Badge: box, Button: button, IconButton: button, DropdownMenuItem: button, Switch: none, EmptyState: empty, Select: none, SegmentedControl: none, Skeleton: none, StatusPanel: ({ action }: { action?: ReactNode }) => <div>{action}</div>, WorkerConfigurationDialog: settings }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String, formatBytes: String, formatRelative: String, formatDuration: String }))
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Meter: () => null }))
vi.mock('./live', () => ({ useRead: () => ({ data: board, loading: false, error: null, refresh: () => undefined }) }))
import { budgetGauges, nestedBudgets } from './board-data'
import { PoliciesView, RecentlyResolved, ResourcesView } from './views'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const config = { budgets: { machine: {}, projects: {}, kinds: {} }, policies: [], priorities: [] }
const summary = { machine: null, top: [], by_project: [], ports: [], cost_today: { usd: 1 }, capabilities: {} }
let board: any
const none = () => undefined
const host = {} as Host

let box: HTMLElement
let unmount: () => void
function draw(view: ReactElement) {
  box = document.createElement('div')
  const root = createRoot(box)
  act(() => root.render(view))
  unmount = () => act(() => root.unmount())
}
const press = (name: string) => act(() => [...box.querySelectorAll('button')].find((b) => b.textContent?.trim() === name)?.click())
const budgets = () => box.querySelector('[aria-label="Budgets"]')?.textContent ?? ''

beforeEach(() => {
  opened.length = 0
  const fleet = { on: true, at: 1, stale: false, budgets: [{ scope: '*', kind: 'daily_cost_usd', limit: 5, used_elsewhere: 0 }] }
  board = { fleet, config, view: { summary, cpu: [], leases: [] }, policies: { effective: config, enforceable: {}, warnings: ["`x` can't run"] }, summary, active: [], leases: [], projectSeries: {} }
})
afterEach(() => unmount())

const policies = <PoliciesView host={host} configurationId="maquina-a-control-plane" projects={[]} />
const resources = <ResourcesView host={host} configurationId="maquina-a-control-plane" active={[]} projects={[]} onOpen={none} onStop={none} />

it.each([
  ['Set a budget', policies],
  ['Edit budget', policies],
  ['Edit', policies],
  ['Change', resources],
])('%s opens the settings of this worker, wherever the page is (D-135)', (name, view) => {
  draw(view)
  press(name)
  expect(opened).toContain('maquina-a-control-plane')
})

it.each([['Policies', policies], ['Resources', resources]])('%s does not say there are no limits while the ones across machines hold (D-135)', (_, view) => {
  draw(view)
  expect(budgets()).not.toContain('No budget is set')
  expect(budgets()).toContain('This machine has no budget of its own. The budgets across my machines still count. They change in iii cloud.')
})

it('with no limit anywhere it says so', () => {
  board.fleet = { on: false, at: null, stale: false, budgets: [] }
  draw(policies)
  expect(budgets()).toContain('No budget is set. Agents start work as soon as they ask.')
})

it('Resources and Policies say the same of the limits that are set, with no name of the inside (D-334)', () => {
  const limited = { ...config, budgets: { machine: { daily_cost_usd: 20, reserve_memory_bytes: 1 }, projects: { pa: { daily_cost_usd: 5 } }, kinds: { 'agent.session': { max_cost_usd: 2, max_duration_s: 7200 } } } }
  Object.assign(board, { config: limited, policies: { ...board.policies, effective: limited }, summary: { ...summary, cost_today: { usd: 4 } }, view: { ...board.view, summary: { ...summary, cost_today: { usd: 4 } } } })
  draw(resources)
  const said = budgets().replace('Change', '')
  unmount()
  draw(policies)
  expect(budgets().replace('today', '')).toBe(said)
  for (const word of ['This machine · cost today', '$4.00', 'of $20.00', 'pa · cost today', 'Memory kept free', 'Each agent session$2.00', 'Each agent session · longest run120 min']) expect(said).toContain(word)
  expect(said).not.toContain('agent.session')
})

it('the limits across machines are set beside the one of this machine, never beside a project\'s (D-334)', () => {
  const fleet = { on: true, at: 1, stale: false, budgets: [{ scope: '*', kind: 'daily_cost_usd', limit: 50, used_elsewhere: 1 }] }
  const own = (machine: object) => {
    const limited = { ...config, budgets: { machine, projects: { pa: { daily_cost_usd: 5 } }, kinds: {} } } as never
    return nestedBudgets(fleet, budgetGauges(limited, [], [], [], String, 4), [], [], String, 4)[0].ownLimit
  }
  expect([own({}), own({ daily_cost_usd: 20 })]).toEqual([null, 20])
})

it('what was resolved says a set as a set, and that it was left to the agent (D-309)', () => {
  const questions = [{ header: 'Dados', question: 'Com quais dados testar?' }, { header: 'Frequência', question: 'Com que frequência?' }]
  const set = { id: 'q', kind: 'question', state: 'resolved', title: 'Com quais dados testar?', description: '2 questions: Dados, Frequência', actions: [{ id: 'answer', label: 'Answer', input: { type: 'questions', questions } }], resolved_by: { origin: 'cloud', actor: { type: 'cloud_user' }, left: true } }
  const one = { ...set, id: 'one', description: 'Which one? The long form.', title: 'Which one?', actions: [{ id: 'answer', label: 'Answer' }], resolved_by: { origin: 'local', actor: { type: 'user' } } }
  board = [set, one]
  draw(<RecentlyResolved host={host} activities={[]} />)
  expect([...box.querySelectorAll('.cp-ui-token')].map((t) => t.textContent)).toEqual(['2 questions: Dados, Frequência Left to the agent by you · iii cloud', 'Which one? Answered by you'])
})
