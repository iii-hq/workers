import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { inOutsidePart, isOutside, isOutsideAgent, outsideActions, outsideCount, outsideParts, outsideStartedBy, outsideStatus, outsideTitle, outsideWhere, stopFailure, stopNote } from './model-outside'
import { isStale } from './api'
import { countsAsRunning, rowKindOf, statusOf } from './model-work'
import type { ActivitySummary } from './types'

const act = (o: Partial<ActivitySummary>): ActivitySummary =>
  ({ id: 'x', kind: 'process.outside', label: 'Process', name: 'node', provider: 'processes', project_id: null, parent_id: null, root_id: null, owner: null, management: 'observed', desired_state: 'running', observed_state: 'running', health: 'ok', reason: null, capabilities: ['stop'], started_at: 0, finished_at: null, cpu_percent: 10, rss_bytes: 100, ports: null, attention_count: 0, cp_rev: 1, ...o }) as ActivitySummary

describe('what is outside', () => {
  it('knows the four kinds', () => {
    expect(isOutsideAgent(act({ kind: 'terminal.agent', attributes: { where: 'outside' } }))).toBe(true)
    expect(isOutsideAgent(act({ kind: 'terminal.agent', attributes: { where: 'pane' } }))).toBe(false)
    expect(isOutsideAgent(act({ kind: 'terminal.agent' }))).toBe(false)
    expect(isOutside(act({ kind: 'process.listener' }))).toBe(true)
    expect(isOutside(act({ kind: 'container' }))).toBe(true)
    expect(isOutside(act({ kind: 'agent.session' }))).toBe(false)
  })
  it('keeps agents with the agents and ports by their project', () => {
    expect(inOutsidePart(act({ kind: 'terminal.agent', attributes: { where: 'outside' } }))).toBe(false)
    expect(inOutsidePart(act({ kind: 'process.listener', project_id: 'p' }))).toBe(false)
    expect(inOutsidePart(act({ kind: 'process.listener', project_id: null }))).toBe(true)
    expect(inOutsidePart(act({ kind: 'process.outside', project_id: 'p' }))).toBe(true)
    expect(outsideCount([act({}), act({ kind: 'agent.session' })])).toBe(1)
  })
  it('orders ports, heavy processes and containers by Docker compose project', () => {
    const parts = outsideParts([
      act({ id: 'c1', kind: 'container', name: 'web', attributes: { compose_project: 'shop' } }),
      act({ id: 'c2', kind: 'container', name: 'solo' }),
      act({ id: 'c3', kind: 'container', name: 'db', attributes: { compose_project: 'shop' } }),
      act({ id: 'h1', cpu_percent: 20 }),
      act({ id: 'h2', cpu_percent: 80 }),
      act({ id: 'l2', kind: 'process.listener', ports: [8080] }),
      act({ id: 'l1', kind: 'process.listener', ports: [3000] }),
    ])
    expect(parts.ports.map((p) => p.id)).toEqual(['l1', 'l2'])
    expect(parts.heavy.map((p) => p.id)).toEqual(['h2', 'h1'])
    expect(parts.containers.map((g) => [g.project, g.rows.map((r) => r.id)])).toEqual([['shop', ['c1', 'c3']], [null, ['c2']]])
    expect(parts.cpu).toBe(150)
  })
})

describe('labels', () => {
  it('names a port by its program, a container with its image', () => {
    expect(outsideTitle(act({ kind: 'process.listener', name: 'node · :3000', attributes: { name: 'node' } }))).toMatchObject({ title: 'node', sub: null })
    expect(outsideTitle(act({ kind: 'process.listener', name: 'vite · :5173' })).title).toBe('vite')
    expect(outsideTitle(act({ kind: 'container', name: 'db', attributes: { image: 'postgres:16' } }))).toEqual({ title: 'db', sub: 'postgres:16', mono: true })
  })
  it('says the status of each kind', () => {
    expect(outsideStatus(act({ kind: 'process.listener' }), false).word).toBe('Listening')
    expect(outsideStatus(act({ kind: 'container', attributes: { state: 'running' } }), false).word).toBe('Running')
    expect(outsideStatus(act({ kind: 'container', attributes: { state: 'exited' } }), false).word).toBe('Exited')
    expect(outsideStatus(act({ kind: 'container', observed_state: 'stopped' }), false).word).toBe('Exited')
    expect(outsideStatus(act({ kind: 'terminal.agent', attributes: { where: 'outside' } }), true)).toMatchObject({ word: 'Waits for you', detail: 'outside tmux', tone: 'warn', pulse: true })
    expect(outsideStatus(act({ kind: 'terminal.agent', attributes: { where: 'outside' } }), false)).toMatchObject({ word: 'Running', detail: 'outside tmux' })
  })
  it('says Unknown when the state is unknown, whatever the kind and the last attributes say', () => {
    const rows = [
      act({ observed_state: 'unknown' }),
      act({ kind: 'process.listener', observed_state: 'unknown' }),
      act({ kind: 'container', observed_state: 'unknown', attributes: { state: 'running' } }),
      act({ kind: 'terminal.agent', observed_state: 'unknown', attributes: { where: 'outside' } }),
    ]
    for (const a of rows) expect(outsideStatus(a, false)).toMatchObject({ word: 'Unknown', tone: 'ghost', pulse: false })
    for (const a of rows) expect(statusOf(a, rowKindOf(a, null), { orphan: false, heavy: null, waitsOn: null, terminalWaits: false, noAgent: false, now: 0 })).toMatchObject({ word: 'Unknown', hollow: true })
  })
  it('does not count an outside agent in an unknown state as running', () => {
    const outside = act({ kind: 'terminal.agent', attributes: { where: 'outside' } })
    expect(countsAsRunning(outside)).toBe(true)
    expect(countsAsRunning({ ...outside, observed_state: 'unknown' })).toBe(false)
  })
  it('starts from Outside iii, and Docker for a container', () => {
    expect(outsideStartedBy(act({}))?.word).toBe('Outside iii')
    expect(outsideStartedBy(act({ kind: 'container' }))?.word).toBe('Docker')
    expect(outsideStartedBy(act({ kind: 'agent.session' }))).toBeNull()
  })
})

describe('actions and the stop question', () => {
  it('offers Open in terminal only when the capability exists', () => {
    const agent = (caps: string[]) => act({ kind: 'terminal.agent', attributes: { where: 'outside' }, capabilities: caps })
    expect(outsideActions(agent(['inspect', 'stop'])).map((a) => a.id)).toEqual(['stop'])
    expect(outsideActions(agent(['inspect', 'stop', 'open'])).map((a) => a.id)).toEqual(['open_terminal', 'stop'])
  })
  it('gives a running container Restart and Stop, an exited one Restart only', () => {
    expect(outsideActions(act({ kind: 'container', capabilities: ['stop', 'restart'], attributes: { state: 'running' } })).map((a) => a.id)).toEqual(['restart', 'stop'])
    expect(outsideActions(act({ kind: 'container', capabilities: ['restart'], attributes: { state: 'exited' } })).map((a) => a.id)).toEqual(['restart'])
  })
  it('gives a port Open and Stop', () => {
    expect(outsideActions(act({ kind: 'process.listener', ports: [3000], capabilities: ['stop', 'adopt'] })).map((a) => a.id)).toEqual(['open_port', 'stop'])
  })
  it('asks in one line, saying what it frees or what stays', () => {
    expect(stopNote(act({ kind: 'process.listener', name: 'node · :3000', ports: [3000], attributes: { name: 'node' } }))).toBe('Frees :3000')
    const program = (attributes: Record<string, unknown>) => act({ kind: 'process.outside', name: 'sh', attributes: { name: 'sh', ...attributes } })
    expect(stopNote(program({ user: 'ana' }))).toBe('ana started it, not iii. Whatever it was doing stops too')
    expect(stopNote(program({}))).toBe("iii didn't start it and doesn't know whose it is. Whatever it was doing stops too")
    expect(stopNote(act({ kind: 'container', name: 'db' }))).toBe('Docker keeps it; Restart brings it back')
    expect(stopNote(act({ kind: 'terminal.agent', name: 'Claude Code', attributes: { where: 'outside' } }))).toBe('Its conversation stays where it runs')
  })
  it("says whose a program is and what it runs, on the row that has Stop (D-140)", () => {
    const mine = act({ kind: 'process.outside', name: 'sh', attributes: { name: 'sh', user: 'ana', command: 'sh backup.sh' } })
    expect(outsideTitle(mine)).toEqual({ title: 'sh', sub: 'sh backup.sh', mono: false })
    expect([outsideWhere(mine), outsideStartedBy(mine)?.word]).toEqual(['Outside iii · ana', 'Outside iii · ana'])
    expect(outsideWhere(act({ kind: 'process.outside', name: 'sh' }))).toBe('Outside iii')
  })
  it('explains a failed stop with the next step', () => {
    expect(stopFailure('node', 'permission_denied').detail).toContain('another user')
    expect(stopFailure('node', 'not_running').headline).toBe('node had already ended')
    expect(stopFailure('node', null).detail).toContain('Try again')
  })
  it('never says the banned words', () => {
    const all = JSON.stringify([stopNote(act({})), stopFailure('x', 'permission'), outsideStatus(act({}), false)])
    expect(all).not.toMatch(/unmanaged|foreign|rogue|unknown process/i)
  })
})

describe('stopping what is outside', () => {
  it('a command that ran is not stale, though it carries its preview (D-46)', () => {
    const ran = { command_id: 'cmd_1', status: 'completed', action: 'stop', results: [], preview: { preview_id: 'pv_1', plan_hash: 'h' } }
    expect(isStale(ran as never)).toBe(false)
    expect(isStale({ status: 'preview_stale', preview: { preview_id: 'pv_2' } } as never)).toBe(true)
  })
})
