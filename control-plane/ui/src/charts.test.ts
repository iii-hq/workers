import { describe, expect, it } from 'vitest'
import { angleOf, arcPath, barsAt, barsOf, buildTimeline, density, fillOf, gaugePath, markerOf, nestedTreemap, packRows, polar, portGroups, squarify, TREE_H, TREE_HEADER, TREE_W, ticks, xOf } from './charts'
import type { ActivitySummary, HistoryEntry } from './types'

function act(id: string, over: Partial<ActivitySummary> = {}): ActivitySummary {
  return {
    id,
    kind: 'shell.job',
    label: 'Shell job',
    name: id,
    provider: 'shell',
    project_id: 'p',
    parent_id: null,
    root_id: null,
    owner: null,
    management: 'managed',
    desired_state: 'running',
    observed_state: 'running',
    health: 'healthy',
    reason: null,
    capabilities: [],
    started_at: 1000,
    finished_at: null,
    cpu_percent: null,
    rss_bytes: null,
    ports: null,
    attention_count: 0,
    cp_rev: 1,
    ...over,
  }
}

const state = (seq: number, activity_id: string, at: number, from: string | null, to: string): HistoryEntry => ({ seq, activity_id, at, type: 'state', from, to, detail: null })

describe('arc gauges', () => {
  it('puts 0 degrees at the top and grows clockwise', () => {
    expect(polar(50, 50, 10, 0)).toEqual({ x: 50, y: 40 })
    expect(polar(50, 50, 10, 90)).toEqual({ x: 60, y: 50 })
  })
  it('sweeps 240 degrees from the lower left to the lower right', () => {
    expect(angleOf(0)).toBe(-120)
    expect(angleOf(0.5)).toBe(0)
    expect(angleOf(1)).toBe(120)
    expect(angleOf(3)).toBe(120)
    expect(angleOf(-1)).toBe(-120)
  })
  it('draws nothing for an empty gauge and a large arc past half', () => {
    expect(gaugePath(50, 50, 40, 0)).toBe('')
    expect(arcPath(50, 50, 40, -120, 120)).toContain(' 0 1 1 ')
    expect(gaugePath(50, 50, 40, 0.2)).toContain(' 0 0 1 ')
  })
  it('turns careful at 80% and over at the limit', () => {
    expect([0.5, 0.8, 1, 1.4].map(fillOf)).toEqual(['ok', 'warn', 'alert', 'alert'])
  })
})

describe('treemap', () => {
  const area = (r: { w: number; h: number }) => r.w * r.h
  it('fills the box and gives each cell its share', () => {
    const cells = squarify([{ key: 'a', value: 6 }, { key: 'b', value: 3 }, { key: 'c', value: 1 }], { x: 0, y: 0, w: 100, h: 50 })
    expect(cells).toHaveLength(3)
    expect(cells.reduce((s, c) => s + area(c.rect), 0)).toBeCloseTo(5000, 3)
    const a = cells.find((c) => c.key === 'a')!
    const b = cells.find((c) => c.key === 'b')!
    expect(area(a.rect) / area(b.rect)).toBeCloseTo(2, 3)
  })
  it('keeps every cell inside the box', () => {
    for (const c of squarify([{ key: 'a', value: 5 }, { key: 'b', value: 4 }, { key: 'c', value: 3 }, { key: 'd', value: 2 }, { key: 'e', value: 1 }], { x: 10, y: 5, w: 60, h: 30 })) {
      expect(c.rect.x).toBeGreaterThanOrEqual(10 - 1e-9)
      expect(c.rect.y).toBeGreaterThanOrEqual(5 - 1e-9)
      expect(c.rect.x + c.rect.w).toBeLessThanOrEqual(70 + 1e-9)
      expect(c.rect.y + c.rect.h).toBeLessThanOrEqual(35 + 1e-9)
    }
  })
  it('keeps a zero-valued owner openable and shares evenly when nothing is measured', () => {
    const cells = squarify([{ key: 'a', value: 10 }, { key: 'b', value: 0 }], { x: 0, y: 0, w: 100, h: 50 })
    expect(area(cells.find((c) => c.key === 'b')!.rect)).toBeGreaterThan(0)
    const even = squarify([{ key: 'a', value: 0 }, { key: 'b', value: 0 }], { x: 0, y: 0, w: 100, h: 50 })
    expect(area(even[0].rect)).toBeCloseTo(area(even[1].rect), 6)
  })
  it('nests activities in a project below its name strip', () => {
    const tree = nestedTreemap([
      { key: 'p1', value: 8, children: [{ key: 'x', value: 5 }, { key: 'y', value: 3 }] },
      { key: 'p2', value: 2, children: [{ key: 'z', value: 2 }] },
    ])
    expect(tree).toHaveLength(2)
    expect(tree.reduce((s, c) => s + area(c.rect), 0)).toBeCloseTo(TREE_W * TREE_H, 3)
    for (const p of tree) {
      for (const c of p.children) {
        expect(c.rect.y).toBeGreaterThanOrEqual(p.rect.y + TREE_HEADER - 1e-9)
        expect(c.rect.y + c.rect.h).toBeLessThanOrEqual(p.rect.y + p.rect.h + 1e-9)
      }
    }
  })
  it('lays out nothing for nothing', () => {
    expect(squarify([], { x: 0, y: 0, w: 10, h: 10 })).toEqual([])
    expect(nestedTreemap([])).toEqual([])
  })
})

describe('ports', () => {
  it('groups ports by owner and puts the unowned last', () => {
    expect(portGroups([{ port: 3000, owner: null }, { port: 8080, owner: 'a' }, { port: 80, owner: 'a' }, { port: 9000, owner: 'b' }])).toEqual([
      { owner: 'a', ports: [80, 8080] },
      { owner: 'b', ports: [9000] },
      { owner: null, ports: [3000] },
    ])
  })
})

describe('timeline', () => {
  const now = 100_000
  it('places a time along the window', () => {
    expect(xOf(50, 0, 100)).toBe(0.5)
    expect(xOf(-5, 0, 100)).toBe(0)
    expect(xOf(500, 0, 100)).toBe(1)
    expect(xOf(5, 10, 10)).toBe(0)
  })
  it('splits an activity into a bar per state', () => {
    const a = act('a', { started_at: 1000, observed_state: 'completed', finished_at: 9000 })
    const bars = barsOf(a, [state(1, 'a', 4000, 'running', 'waiting'), state(2, 'a', 6000, 'waiting', 'running'), state(3, 'a', 9000, 'running', 'completed')], now)
    expect(bars.map((b) => [b.tone, b.from, b.to])).toEqual([
      ['run', 1000, 4000],
      ['wait', 4000, 6000],
      ['run', 6000, 9000],
    ])
  })
  it('lets a running activity reach now', () => {
    const [bar] = barsOf(act('a', { started_at: 5000 }), [], now)
    expect(bar).toMatchObject({ from: 5000, to: now, live: true, tone: 'run' })
  })
  it('stacks overlapping activities in rows', () => {
    const rows = packRows([{ from: 0, to: 10 }, { from: 5, to: 15 }, { from: 12, to: 20 }])
    expect(rows.map((r) => r.length)).toEqual([2, 1])
  })
  it('marks failures and questions as diamonds and says nothing for plain moves', () => {
    expect(markerOf(state(1, 'a', 5, 'running', 'failed'))).toMatchObject({ shape: 'diamond', tone: 'fail' })
    expect(markerOf(state(2, 'a', 5, 'running', 'waiting'))).toMatchObject({ shape: 'diamond', tone: 'wait', word: 'Asked you' })
    expect(markerOf(state(3, 'a', 5, 'waiting', 'running'))).toBeNull()
    const health = (detail: string | null, to = 'degraded') => ({ seq: 4, activity_id: 'a', at: 5, type: 'health', from: to === 'degraded' ? null : 'degraded', to, detail })
    expect(markerOf(health(null))?.word).toBe('Stopped answering')
    expect(markerOf(health('did_not_settle'))?.word).toBe('Did not do what was asked')
    expect(markerOf(health('did_not_stop'))?.word).toBe('Did not stop')
    // Its end is no mark of its own, also when something else asked still holds.
    expect(markerOf(health('did_not_stop', 'unknown'))).toBeNull()
    expect(markerOf({ ...health('did_not_stop'), from: 'degraded' })).toBeNull()
  })
  it('"Did not stop" holds until the entry that ends it, or until now while the activity says so', () => {
    const start = { seq: 4, activity_id: 'a', at: 50_000, type: 'health', from: null, to: 'degraded', detail: 'did_not_stop' }
    const of = (history: HistoryEntry[], over = {}) =>
      buildTimeline({ activities: [act('a', { started_at: 10_000, ...over })], history, commands: [], now, by: 'project', projectName: () => 'P' }).lanes[0].rows[0].markers
    expect(of([start, { ...start, seq: 6, at: 70_000, from: 'degraded', to: 'unknown' }])).toMatchObject([{ at: 50_000, until: 70_000 }])
    expect(of([start], { did_not: { action: 'stop', since: 50_000, item_id: 'i' } })).toMatchObject([{ until: now }])
    // The end of another one is not its end.
    expect(of([start, { ...start, seq: 6, at: 70_000, from: 'degraded', to: 'degraded', detail: 'did_not_pause' }])[0].until).toBeUndefined()
    // Its end was not read and nothing says it holds: no length is made up.
    expect(of([start])[0].until).toBeUndefined()
  })
  it('a fix sent without asking is a mark, a file it changed is only in the list', () => {
    const own = (type: string) => ({ seq: 4, activity_id: 'a', at: 5, type, from: null, to: null, detail: null })
    expect(markerOf(own('sent_by_the_fix'))).toMatchObject({ shape: 'round', sent: true, word: 'Sent the fix without asking' })
    expect(markerOf(own('file_changed_by_the_fix'))).toBeNull()
  })
  it('puts lanes per project, workers under Infrastructure, and each command on its target', () => {
    const t = buildTimeline({
      activities: [act('a', { started_at: 20_000 }), act('w', { kind: 'worker.engine', project_id: null, started_at: 30_000 })],
      history: [state(1, 'a', 50_000, 'running', 'failed')],
      commands: [{ id: 'c1', at: 60_000, action: 'stop', origin: 'agent', status: 'completed', activity_id: 'a', project_id: null, counts: null }],
      now,
      by: 'project',
      projectName: (id) => (id === 'p' ? 'Project' : 'Other'),
    })
    expect(t.lanes.map((l) => l.label)).toEqual(['Project', 'Infrastructure'])
    expect(t.lanes[0].rows[0].markers.map((m) => m.shape)).toEqual(['diamond', 'round'])
    expect(t.lanes[0].rows[0].markers[1]).toMatchObject({ origin: 'agent', word: 'Stop' })
    expect(t.from).toBeLessThanOrEqual(20_000)
    expect(t.to).toBe(now)
  })
  it('groups by the agent that started the work', () => {
    const t = buildTimeline({
      activities: [act('root', { kind: 'agent.session', name: 'Agent' }), act('child', { root_id: 'root', parent_id: 'root' })],
      history: [],
      commands: [],
      now,
      by: 'agent',
      projectName: () => 'x',
    })
    expect(t.lanes).toHaveLength(1)
    expect(t.lanes[0]).toMatchObject({ label: 'Agent', count: 2 })
  })
  it('finds the bars under the playhead', () => {
    const t = buildTimeline({ activities: [act('a', { started_at: 20_000 })], history: [], commands: [], now, by: 'project', projectName: () => 'P' })
    expect(barsAt(t, 50_000)).toHaveLength(1)
    expect(barsAt(t, 10_000)).toHaveLength(0)
  })
  it('counts events per slice and spaces the axis', () => {
    expect(density([0, 1, 9, 10, 11], 0, 10, 2)).toEqual([2, 2])
    expect(ticks(0, 100)).toEqual([0, 25, 50, 75, 100])
  })
})
