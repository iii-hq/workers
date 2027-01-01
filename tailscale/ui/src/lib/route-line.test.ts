import { describe, expect, it } from 'vitest'
import { routeLine, type RouteLineInput } from './route-line'

const route: RouteLineInput = {
  route: 'studio',
  exit_nodes: ['west', 'east'],
  locked: false,
  on_down: 'fail-over',
}
const west = { name: 'west', online: true, in_use: true }
const east = { ...west, name: 'east' }
const switched = { up: true, exit_node: east, cause: 'switched-over' } as const

describe('the line for an egress route', () => {
  it('leaves all nodes unmarked before the first check', () => {
    expect(routeLine(route)).toMatchObject({
      result: 'Not checked yet',
      nodes: [{ name: 'west', label: null }, { name: 'east', label: null }],
      note: null,
      detail: null,
    })
  })

  it('shows the first node in use, even without the optional fields', () => {
    const line = routeLine({ ...route, locked: true, state: { up: true, exit_node: west } })
    expect(line).toMatchObject({
      result: 'Up',
      detail: null,
      locked: true,
      confined: false,
      note: null,
      nodes: [{ name: 'west', label: 'in use' }, { name: 'east', label: 'not in use' }],
      sentence: 'studio is up, leaves through west, locked, east not in use.',
    })
  })

  it.each([true, false, null])('uses the report for the first node after a switch (online %s)', (online) => {
    const state = { ...switched, exit_nodes: [{ name: 'east', online: true }, { name: 'west', online }] }
    expect(routeLine({ ...route, state })).toMatchObject({
      result: 'Up',
      detail: 'On a backup exit node',
      nodes: [{ name: 'west', label: online === false ? 'offline' : 'not in use' }, { name: 'east', label: 'in use' }],
    })
  })

  it.each(['by-hand', 'started', 'switched-back', 'outside', undefined] as const)('does not infer a backup from %s', (cause) => {
    const line = routeLine({ ...route, state: { ...switched, cause } })
    expect(line.detail).toBe('Not its first exit node')
    expect(line.nodes[0].label).toBe('not in use')
    expect(line.sentence).not.toContain('backup')
  })

  it('requires the matching policy and a different node to say backup', () => {
    expect(routeLine({ ...route, on_down: 'fail-closed', state: switched }).detail).toBe('Not its first exit node')
    expect(routeLine({ ...route, state: { ...switched, exit_node: west } }).detail).toBeNull()
  })

  it('does not draw a way out when down, even if the daemon still uses a node', () => {
    const state = { up: false, exit_node: { ...west, online: false }, reason: 'The node did not answer.' }
    expect(routeLine({ ...route, state })).toMatchObject({
      result: 'Down',
      reason: state.reason,
      detail: null,
      nodes: [{ name: 'west', label: null }, { name: 'east', label: null }],
      note: 'It refuses requests while it is down.',
    })
    const exit_nodes = [{ name: 'west', online: null }, { name: 'east', online: false }]
    const line = routeLine({ ...route, state: { ...state, exit_nodes, confined: true } })
    expect(line.nodes).toEqual([{ name: 'west', label: null }, { name: 'east', label: 'offline' }])
    expect(line.sentence).not.toContain('leaves through')
    expect(line.note).toBe('It refuses requests while it is down. Its node cannot connect past its exit node.')
    expect(line.confined).toBe(true)
    expect(line.locked).toBe(false)
  })

  it('keeps the first and active nodes in order, and counts each hidden node once', () => {
    const exit_nodes = ['west', 'north', 'south', 'east', 'hub']
    const five = { ...route, exit_nodes, state: switched }
    expect(routeLine(five).nodes.map((node) => node.name)).toEqual(['west', 'east'])
    expect(routeLine(five).more).toBe(3)
    expect(routeLine({ ...five, state: { up: true, exit_node: west } }).more).toBe(4)
    expect(routeLine(five, true).nodes.map((node) => node.name)).toEqual(exit_nodes)
    expect(routeLine(five, true).more).toBe(0)
    expect(routeLine(five).main).toBe(1)
    expect(routeLine(five, true).main).toBe(3)
    expect(routeLine({ ...route, exit_nodes }).main).toBe(0)
    expect(routeLine({ ...route, exit_nodes: exit_nodes.slice(0, 3) }).more).toBe(0)
  })
})
