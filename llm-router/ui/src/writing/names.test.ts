import { expect, it } from 'vitest'
import type { Kind, Live } from './live'
import { allKinds, automaticLabel, kindLabel, kindNote, orderLabel } from './names'

const models = [{ id: 'openai::gpt-6-luna', label: 'GPT-6 Luna' }]
const live = (change: Partial<Live>): Live => ({
  kinds: { list: [], error: null },
  automaticModel: null,
  chosenModel: null,
  models: { list: models, error: null },
  projects: null,
  loading: false,
  refresh: () => {},
  ...change,
})

it('names the model the router takes', () => {
  expect(automaticLabel(live({ automaticModel: 'openai::gpt-6-luna' }))).toBe('Automatic · GPT-6 Luna')
  expect(automaticLabel(live({ automaticModel: 'local::tiny' }))).toBe('Automatic · local::tiny')
  expect(automaticLabel(live({}))).toBe('Automatic · no model yet')
  // An answer that is missing says nothing about the models.
  expect(automaticLabel(live({ loading: true }))).toBe('Automatic')
  expect(automaticLabel(live({ kinds: { list: [], error: 'timeout' } }))).toBe('Automatic')
})

it('says what an entry of the order stands for', () => {
  expect(orderLabel('openai::gpt-6-luna', models)).toBe('GPT-6 Luna, from openai')
  expect(orderLabel('gpt-6-luna', models)).toBe('gpt-6-luna, from any provider')
  expect(orderLabel('antigravity::default', models)).toBe('The usual model of antigravity')
  expect(orderLabel('default', models)).toBe('The usual model of every provider')
})

it('lists titles first, and kinds that only have settings as stopped', () => {
  const kind = (id: string, label: string): Kind => ({ id, label, worker: 'w', running: true, defaults: null })
  const saved = { kinds: { email: {} }, scopes: { 'repo:o/n': { kinds: { branch: {} } } } }
  const kinds = allKinds([kind('chat', 'Chat title'), kind('commit', 'Commit message'), kind('title', 'Title')], saved)
  expect(kinds.map(({ id, running }) => [id, running])).toEqual([
    ['title', true],
    ['chat', true],
    ['branch', false],
    ['commit', true],
    ['email', false],
  ])
})

// Prevents: two rows for titles that nobody can tell apart.
it('says what each kind is for', () => {
  const kind = (id: string, label: string): Kind => ({ id, label, worker: 'ide', running: true, defaults: null })
  const kinds = [kind('title', 'Title'), kind('chat', 'Chat title'), kind('commit', 'Commit message')]
  expect(kinds.map((one) => [kindLabel(one), kindNote(one)])).toEqual([
    ['All titles', 'Chat titles follow these settings too, where theirs are empty.'],
    ['Chat titles', 'What your chats are called.'],
    ['Commit message', 'Used by the ide worker.'],
  ])
  const stopped = { ...kinds[2], running: false }
  expect(kindNote(stopped)).toBe('Its worker is stopped. Your settings are kept.')
})
