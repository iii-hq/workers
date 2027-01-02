import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { sentinelRowSummary } from './words.ts'

const ok = (details) => ({ content: [], details })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }
const g = { group_id: 'g1' }
const toProblem = (text = 'a problem') => ({ link: { text, to: { page: 'sentinel', context: g } } })
const toChat = (text) => ({ link: { text, to: { session: 's1' } } })

const words = (name, input, extra) =>
  sentinelRowSummary({ id: 'm', role: 'function-call', functionId: `sentinel::${name}`, input, createdAt: 0, ...extra })

const ROWS = [
  ['groups::resolve', g, { output: ok({}) }, { title: 'Marked a problem as solved', ...toProblem() }],
  ['groups::ignore', g, { running: true }, { title: 'Ignoring a problem' }],
  ['groups::ignore', g, { output: denied }, { title: 'Declined to ignore a problem' }],
  ['groups::reopen', g, { output: { error: 'no' } }, { title: 'Failed to reopen a problem' }],
  ['groups::resolve', undefined, { running: true }, null],
  ['groups::get', g, { output: ok({ group: { title: 'No such key' } }) }, { title: 'Looked up “No such key”', ...toProblem('“No such key”') }],
  ['groups::link', { ...g, url: 'https://x.dev/1' }, { output: ok({}) }, { title: 'Linked a problem to its fix', ...toProblem() }],
  ['groups::link', g, { pendingApproval: true }, { title: 'Remove the link to the fix of a problem' }],
  ['groups::link', g, { running: true }, null],
  ['investigate', g, { output: ok({ session_id: 's1', existing: false }) }, { title: 'Started an investigation of a problem', ...toChat('an investigation') }],
  ['investigate', g, { output: ok({ session_id: 's1', existing: true }) }, { title: 'Found an investigation that already runs', ...toChat('an investigation') }],
  [
    'investigate_many',
    { group_ids: ['g1', 'g2'] },
    { output: ok({ session_id: 's1', existing: true }) },
    { title: 'Found the investigation this request already made', ...toChat('the investigation') },
  ],
  ['investigate', { ...g, mode: 'chat' }, { output: ok({ session_id: 's1' }) }, { title: 'Opened a chat about a problem', ...toChat('a chat') }],
  ['investigations::cancel', {}, { output: ok({ session_id: 's1', status: 'cancelled' }) }, { title: 'Stopped an investigation', ...toChat('an investigation') }],
  ['investigations::cancel', {}, { output: ok({ session_id: 's1', status: 'completed' }) }, { title: 'Found no running investigation to stop', subtitle: 'It is completed' }],
  ['evidence::get', {}, { output: ok({ pruned: true }) }, { title: 'Found nothing kept about an error', subtitle: 'It was removed, or there was no room to keep it' }],
  ['trace::get', {}, { output: ok({ trace: null, redactions: 0 }) }, { title: 'Found no trace to read', subtitle: 'The engine no longer has it' }],
  ['diagnosis::record', g, { output: ok({ diagnosis_id: 'd' }) }, { title: 'Recorded a diagnosis of a problem', ...toProblem() }],
  ['ingest', {}, { output: ok({}) }, null],
]

describe('sentinelRowSummary', () => {
  for (const [index, [name, input, extra, summary]] of ROWS.entries())
    it(`${name}, row ${index}`, () => assert.deepEqual(words(name, input, extra), summary))

  it('a long title keeps its link', () => {
    const { title, link } = words('groups::get', g, { output: ok({ group: { title: 'x'.repeat(400) } }) })
    assert.ok(title.length < 160 && title.includes(link.text))
  })
})
