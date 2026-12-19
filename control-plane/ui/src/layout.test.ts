import { describe, expect, it } from 'vitest'
import { ancestorsOf, descendantsOf, layoutMap, pathLayout, radiusOf, ringShare } from './layout'
import { groupWork } from './model'
import type { ActivitySummary } from './types'

function a(id: string, over: Partial<ActivitySummary> = {}): ActivitySummary {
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
    started_at: 1,
    finished_at: null,
    cpu_percent: null,
    rss_bytes: null,
    ports: null,
    attention_count: 0,
    cp_rev: 1,
    ...over,
  }
}

const rows = [a('root'), a('left', { parent_id: 'root', started_at: 2 }), a('right', { parent_id: 'root', started_at: 3 }), a('leaf', { parent_id: 'left' })]

describe('the map layout', () => {
  const layout = layoutMap(groupWork(rows, [], []))

  it('places each node once, deeper nodes further right, a parent between its children', () => {
    expect(layout.nodes).toHaveLength(4)
    const at = (id: string) => layout.byId.get(id)!
    expect(at('left').x).toBeGreaterThan(at('root').x)
    expect(at('leaf').x).toBeGreaterThan(at('left').x)
    expect(at('root').y).toBeGreaterThan(Math.min(at('leaf').y, at('right').y) - 1)
    expect(at('root').y).toBeLessThan(Math.max(at('leaf').y, at('right').y) + 1)
  })

  it('draws one spawn line per child inside a region', () => {
    expect(layout.edges.map((e) => e.id).sort()).toEqual(['spawn:left>leaf', 'spawn:root>left', 'spawn:root>right'])
  })

  it('lays the same work out the same way', () => {
    expect(JSON.stringify(layoutMap(groupWork(rows, [], [])))).toBe(JSON.stringify(layout))
  })

  it('packs regions without overlap', () => {
    const many = layoutMap(
      groupWork(['p1', 'p2', 'p3', 'p4', 'p5'].map((p) => a(p, { project_id: p })), [], []),
    )
    const regions = many.regions
    for (const r of regions) for (const s of regions) {
      if (r === s) continue
      const apart = r.x + r.w <= s.x || s.x + s.w <= r.x || r.y + r.h <= s.y || s.y + s.h <= r.y
      expect(apart).toBe(true)
    }
  })

  it('walks up and down the tree', () => {
    expect(ancestorsOf(layout, 'leaf')).toEqual(['leaf', 'left', 'root'])
    expect(descendantsOf(layout, 'root').sort()).toEqual(['leaf', 'left', 'right'])
  })

  it('sizes a node by memory and rings it by CPU', () => {
    expect(radiusOf(null, 100)).toBe(14)
    expect(radiusOf(100, 100)).toBeGreaterThan(radiusOf(25, 100))
    expect(ringShare(50)).toBe(0.5)
    expect(ringShare(400)).toBe(1)
    expect(ringShare(null)).toBe(0)
  })
})

describe('the path of one activity', () => {
  const chain = [
    { id: 'r', name: 'Run', kind: 'workflow.run' },
    { id: 's', name: 'Step', kind: 'workflow.node' },
    { id: 'j', name: 'Job', kind: 'shell.job' },
  ]
  it('runs from the person to the activity, with its relations off the axis', () => {
    const layout = pathLayout(chain, true, [{ id: 'w', name: 'Worker', kind: 'other' }], [{ id: 'b', name: 'Browser', kind: 'other' }], false)
    expect(layout.nodes.map((n) => n.role)).toEqual(['you', 'chain', 'chain', 'self', 'dependent', 'depends'])
    const xs = layout.nodes.filter((n) => ['you', 'chain', 'self'].includes(n.role)).map((n) => n.x)
    expect([...xs].sort((p, q) => p - q)).toEqual(xs)
    expect(layout.nodes.every((n) => n.x >= 0 && n.y >= 0)).toBe(true)
  })
  it('turns the axis down on a phone', () => {
    const layout = pathLayout(chain, false, [], [], true)
    const ys = layout.nodes.map((n) => n.y)
    expect([...ys].sort((p, q) => p - q)).toEqual(ys)
    expect(new Set(layout.nodes.map((n) => n.x)).size).toBe(1)
  })
})

describe('a group of loose nodes', () => {
  it('wraps into columns of four so it stays short', () => {
    const loose = layoutMap(groupWork(['a', 'b', 'c', 'd', 'e', 'f'].map((id) => a(id, { project_id: null })), [], []))
    const ys = new Set(loose.nodes.map((n) => n.y))
    expect(ys.size).toBe(4)
    expect(new Set(loose.nodes.map((n) => n.x)).size).toBe(2)
  })
})
