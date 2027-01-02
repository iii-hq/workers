import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { a2uiRowSummary } from './words'

const ok = (details: unknown) => ({ content: [], details })
const receipt = (over: Record<string, unknown> = {}) =>
  ok({ surface_id: 'triage', title: 'Incident Triage', status: 'active', revision: 6, ...over })

function words(name: string, input: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return a2uiRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `a2ui::${name}`,
    input,
    output: receipt(),
    createdAt: 0,
    ...extra,
  })
}
const link = { text: 'Incident Triage', to: { page: 'a2ui', context: { surfaceId: 'triage' } } }

describe('a2uiRowSummary', () => {
  it.each([
    ['generate', {}, 'Made Incident Triage'],
    ['surface::apply', {}, 'Drew Incident Triage'],
    ['surface::get', {}, 'Read Incident Triage'],
    ['surface::undo', {}, 'Took Incident Triage back to an older version'],
    ['surface::duplicate', { surface_id: 'old' }, 'Made the copy Incident Triage'],
    ['surface::pin', { pinned: false }, 'Unpinned Incident Triage'],
    ['binding::set', {}, 'Connected Incident Triage to live data'],
    ['template::apply', { template_id: 't' }, 'Made Incident Triage from a template'],
  ])('%s names the interface and opens it', (name, input, title) => {
    expect(words(name, input)).toEqual({ title, link })
  })

  it.each([
    ['generate', { title: 'Orders' }, { running: true }, 'Making Orders'],
    ['generate', undefined, { running: true }, 'Making an interface'],
    ['surface::delete', { surface_id: 'triage' }, { pendingApproval: true }, 'Delete triage'],
    ['surface::duplicate', { surface_id: 'triage' }, { running: true }, 'Copying triage'],
    ['surface::patch', { surface_id: 'triage' }, { output: { error: 'stale' } }, 'Failed to change triage'],
    [
      'surface::delete',
      { surface_id: 'triage' },
      { output: { error: { details: { status: 'denied', denied_by: 'user' } } } },
      'Declined to delete triage',
    ],
  ])('%s has the tense of the call, and no link: %#', (name, input, extra, title) => {
    expect(words(name, input, { output: undefined, ...extra })).toEqual({ title })
  })

  it('a batch that deleted one says so', () => {
    const gone = receipt({ status: 'deleted', title: 'deleted surface' })
    expect(words('surface::apply', {}, { output: gone })).toEqual({ title: 'Deleted triage' })
    // Its messages are redacted, so nobody can say which of the three it is.
    expect(words('surface::apply', {}, { pendingApproval: true, output: undefined })).toEqual({
      title: 'Make, change or delete an interface',
    })
    expect(words('surface::apply', {}, { output: ok(null) })).toBeNull()
  })

  it('counts only what the answer lists', () => {
    expect(words('surface::list', {}, { output: ok({ surfaces: [{}, {}] }) })?.title).toBe('Listed 2 interfaces')
    expect(words('template::list', {}, { output: ok(null) })?.title).toBe('Listed templates')
  })

  it('stays quiet without what it needs and for the calls of the page', () => {
    for (const name of ['template::delete', 'surface::pin', 'action', 'binding::refresh'])
      expect(words(name, undefined)).toBeNull()
  })
})
