import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { stateRowSummary } from '../src/function-call-message/words.ts'

const ok = (details: unknown) => ({ content: [], details })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }
const cart = { scope: 'shop', key: 'cart' }

const words = (name: string, input: unknown, extra: object) =>
  stateRowSummary({ id: 'm', role: 'function-call', functionId: `state::${name}`, input, createdAt: 0, ...extra })

const ROWS: [string, unknown, object, object | null][] = [
  [
    'compare-and-set',
    cart,
    { output: ok({ swapped: true }) },
    {
      title: 'Saved shop / cart in state',
      link: { text: 'shop / cart', to: { page: 'state-manager', context: cart } },
    },
  ],
  [
    'compare-and-set',
    cart,
    { output: ok({ swapped: false, current: 1 }) },
    { title: 'Did not save shop / cart in state', subtitle: 'It already has a value' },
  ],
  [
    'compare-and-set',
    { ...cart, expected: 1 },
    { output: ok({ swapped: false, current: 2 }) },
    { title: 'Did not save shop / cart in state', subtitle: 'Its value is not the expected one' },
  ],
  ['compare-and-set', cart, { running: true }, { title: 'Saving shop / cart in state' }],
  [
    'compare-and-set',
    { ...cart, value: null },
    { pendingApproval: true },
    { title: 'Delete shop / cart in state' },
  ],
  [
    'compare-and-set',
    { ...cart, expected: 1, value: null },
    { output: ok({ swapped: false, current: 2 }) },
    { title: 'Did not delete shop / cart in state', subtitle: 'Its value is not the expected one' },
  ],
  ['compare-and-set', cart, { output: { error: 'no' } }, { title: 'Failed to save shop / cart in state' }],
  ['compare-and-set', cart, { output: denied }, { title: 'Declined to save shop / cart in state' }],
  ['compare-and-set', { scope: 'shop' }, { running: true }, null],
  ['list_keys', { scope: 'shop' }, { output: ok({ keys: ['a'] }) }, { title: 'Listed 1 key of shop in state' }],
  ['list_keys', { scope: 'shop' }, { running: true }, { title: 'Listing the keys of shop in state' }],
  ['list_keys', undefined, { running: true }, null],
  ['entries', { scope: 'shop' }, { output: ok({ entries: [] }) }, { title: 'Read shop in state' }],
  ['scopes', {}, { output: ok({ scopes: [] }) }, { title: 'Listed the groups in state' }],
  ['watchers', cart, { output: ok({ watchers: [] }) }, { title: 'Looked up who follows shop / cart in state' }],
  // The console words this one.
  ['get', cart, { output: ok(1) }, null],
]

describe('stateRowSummary', () => {
  for (const [index, [name, input, extra, summary]] of ROWS.entries())
    it(`${name}, row ${index}`, () => assert.deepEqual(words(name, input, extra), summary))
})
