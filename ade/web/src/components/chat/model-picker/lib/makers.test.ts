import { expect, it } from 'vitest'
import { agentModelNames, makerOf } from './makers'

const named = (...rows: Array<[id: string, label: string]>) =>
  agentModelNames(rows.map(([id, label]) => ({ id: `agent::${id}`, label })))

it('cuts what stands in brackets while the name is the only one without it', () => {
  expect(named(['a', 'acme 3 (preview)'], ['b', 'acme 4'])).toEqual([
    'Acme 3',
    'Acme 4',
  ])
})

it('keeps the brackets that tell models apart', () => {
  expect(
    named(['a', 'acme 3'], ['b', 'acme 3 (high)'], ['c', 'acme 3 (low)']),
  ).toEqual(['Acme 3', 'Acme 3 (High)', 'Acme 3 (Low)'])
})

it('goes by the id where two are called the same', () => {
  expect(
    named(['acme-3-a', 'acme 3'], ['acme-3-b', 'acme 3'], ['c', 'acme 4']),
  ).toEqual(['acme-3-a', 'acme-3-b', 'Acme 4'])
})

it('leaves one name to the models of two providers', () => {
  const rows = ['one::acme-3', 'two::acme-3'].map((id) => ({
    id,
    label: 'acme 3',
  }))
  expect(agentModelNames(rows)).toEqual(['Acme 3', 'Acme 3'])
})

it('takes the maker a row names before the one its name would say', () => {
  expect(makerOf({ label: 'gpt 6', maker: 'acme' })).toBe('acme')
  expect(makerOf({ label: 'gpt 6' })).toBe('openai')
  expect(makerOf({ label: 'something else' })).toBeNull()
})
