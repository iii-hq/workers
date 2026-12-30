import { expect, it } from 'vitest'
import { publishSessionParents, sessionPartOf } from './session-parents'

it('gives another answer only when a link has changed', () => {
  const rows = [
    { id: 'chat', since: 1 },
    { id: 'agent', parent: 'chat', since: 2 },
  ]
  publishSessionParents(rows)
  const partOf = sessionPartOf()
  expect(partOf('agent')).toEqual({ parent: 'chat', since: 2 })
  expect(partOf('chat')).toBeUndefined()
  publishSessionParents(rows.map((row) => ({ ...row })))
  expect(sessionPartOf()).toBe(partOf)
  publishSessionParents(rows.slice(0, 1))
  expect(sessionPartOf()('agent')).toBeUndefined()
})
