import type { Host } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { resolveBrowserPaneVisibility } from './browser'
import {
  agentGroup,
  agentOrigin,
  agentsAdapter,
  COLLECTIONS,
  kitsRouteFromContext,
  originLabel,
  skillGroup,
} from './index'

vi.mock('@iii-dev/console-ui', () => ({
  Button: () => null,
  CodeEditor: () => null,
  Input: () => null,
  MarkdownPreview: () => null,
  PageHeader: () => null,
  PageShell: () => null,
  PageSidebar: () => null,
  SegmentedControl: () => null,
}))

it('lists the bundled base agent as an editable copy-on-write row', async () => {
  const call = vi.fn(async (functionId: string) => {
    if (functionId === 'directory::agents::list') {
      return {
        agents: [
          {
            id: 'iii',
            name: 'iii',
            description: 'Base.',
            logo: null,
            icon: null,
            color: null,
            modified_at: '',
            builtin: true,
          },
          {
            id: 'lead',
            name: 'Lead',
            description: 'Leads.',
            logo: null,
            icon: 'code',
            color: null,
            modified_at: '2026-01-01T00:00:00Z',
          },
        ],
      }
    }
    throw new Error(`unexpected function: ${functionId}`)
  })
  const host = { iii: { browserId: 'browser-1', call } } as unknown as Host

  const rows = await agentsAdapter.list(host)
  expect(rows.find((row) => row.key === 'iii')).toMatchObject({
    title: 'iii',
    fine: 'Built-in · edits save a local override',
    noDelete: true,
  })
  expect(rows.find((row) => row.key === 'lead')?.noDelete).toBeUndefined()
})

/* System prompts are NOT a collection here: they have no authoring surface in
   the console (the chat picker only reads them). Pinned so the tab cannot
   quietly come back. */
it('browses agent profiles, skills and kits only, in that order', () => {
  expect(COLLECTIONS.map((c) => c.value)).toEqual(['agents', 'skills', 'kits'])
})

it('shows only the creation form when a narrow browser starts a new entry', () => {
  expect(
    resolveBrowserPaneVisibility({
      narrow: true,
      selected: null,
      creating: true,
    }),
  ).toEqual({ showSide: false, showDoc: true })

  expect(
    resolveBrowserPaneVisibility({
      narrow: true,
      selected: 'existing-agent',
      creating: false,
    }),
  ).toEqual({ showSide: false, showDoc: true })

  expect(
    resolveBrowserPaneVisibility({
      narrow: true,
      selected: null,
      creating: false,
    }),
  ).toEqual({ showSide: true, showDoc: false })

  expect(
    resolveBrowserPaneVisibility({
      narrow: false,
      selected: null,
      creating: true,
    }),
  ).toEqual({ showSide: true, showDoc: true })
})

it('opens a kit plan or an installed kit from a panel context', () => {
  expect(kitsRouteFromContext({ plan_id: 'kp_1' })).toEqual({ view: 'plan', planId: 'kp_1' })
  expect(kitsRouteFromContext({ kit: 'acme/team' })).toEqual({ view: 'kit', kit: 'acme/team' })
  expect(kitsRouteFromContext({ action: 'install' })).toEqual({ view: 'install' })
  expect(kitsRouteFromContext({})).toEqual({ view: 'home' })
})

it('labels each profile with where it came from', () => {
  const row = { id: 'x', name: 'X', description: '', logo: null, icon: null, color: null, modified_at: '' }
  expect(agentOrigin({ ...row, source: { kind: 'kit', kit: 'acme/team', modified: true } })).toMatch(
    /^kit acme\/team · edited/,
  )
  expect(agentOrigin({ ...row, source: { kind: 'worker', worker: 'kanban' } })).toMatch(/^worker kanban/)
  expect(agentOrigin({ ...row, source: { kind: 'local' } })).toMatch(/^local/)
  expect(agentOrigin({ ...row, builtin: true, source: { kind: 'builtin' } })).toBe(
    'Built-in · edits save a local override',
  )
})

it('gives profile rows a short origin label', () => {
  const row = { id: 'x', name: 'X', description: '', logo: null, icon: null, color: null, modified_at: '' }
  expect(originLabel({ ...row, source: { kind: 'kit', kit: 'acme/team', modified: true } })).toBe(
    'kit acme/team · edited',
  )
  expect(originLabel({ ...row, source: { kind: 'worker', worker: 'kanban' } })).toBe('worker kanban')
  expect(originLabel({ ...row, builtin: true })).toBe('built-in')
  expect(originLabel(row)).toBeUndefined()
})

it('groups skills by their first id segment, single segments standalone', () => {
  expect(skillGroup('kanban/tickets/create')).toBe('kanban')
  expect(skillGroup('harness/orchestration')).toBe('harness')
  expect(skillGroup('ab-testing')).toBe('')
})

it('groups profiles by where they came from', () => {
  const row = { id: 'x', name: 'X', description: '', logo: null, icon: null, color: null, modified_at: '' }
  expect(agentGroup({ ...row, source: { kind: 'local' } }).group).toBe('yours')
  expect(agentGroup({ ...row, source: { kind: 'global' } }).group).toBe('yours')
  expect(agentGroup({ ...row, source: { kind: 'kit', kit: 'a/b' } }).group).toBe('kit')
  expect(agentGroup({ ...row, source: { kind: 'worker', worker: 'kanban' } }).group).toBe('worker')
  expect(agentGroup({ ...row, builtin: true }).group).toBe('builtin')
})

it('lets the agent form own the Create action while a new agent is written', () => {
  expect(agentsAdapter.customFormOwnsCreateBar).toBe(true)
  expect(agentsAdapter.customFormOwnsWorkspaceHeader).toBe(true)
})
