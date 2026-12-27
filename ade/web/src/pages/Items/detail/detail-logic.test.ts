import { describe, expect, it } from 'vitest'
import type { Check } from '../types'
import { summarizeChecks } from './checks'
import { answerWith, HEAD, NEWER, said } from './detail.fixtures'
import { joinTalk, putBefore } from './earlier-talk'
import { missingWords, noticesOf } from './notice-words'
import { adfText, readableMarkdown } from './readable-markdown'
import { keepSeen, movedTo } from './seen-commit'
import { newestFirst, timelineRows } from './talk-order'

describe('a push while somebody reads', () => {
  const seen = answerWith({ checks: [] })
  const branch = { head: 'winter', base: 'main', head_sha: NEWER }
  const latest = answerWith(
    {
      talk: [said('new')],
    },
    { branch, state: { category: 'closed' } },
  )

  it('keeps the commit, while the conversation goes on', () => {
    expect(movedTo(seen, latest)).toBe('head')
    const shown = keepSeen(seen, latest)
    expect(shown.item.branch?.head_sha).toBe(HEAD)
    expect(shown.talk).toHaveLength(1)
    expect(shown.item.state.category).toBe('closed')
  })

  it('notices another base as well', () => {
    const base = { head: 'winter', base: 'trunk', head_sha: HEAD }
    expect(movedTo(seen, answerWith({}, { branch: base }))).toBe('base')
    expect(movedTo(seen, answerWith())).toBeNull()
  })
})

describe('the conversation', () => {
  const review = said('review', { kind: 'review', name: 'commented' })
  // A thread stands at its review, with the time of its first comment.
  const thread = said('thread', { kind: 'thread', at: '2026-11-01T10:00:00Z' })
  const talk = [said('first'), review, thread, said('last')]

  it('stays in the service’s order, also from its other end', () => {
    const ids = (entries: typeof talk) => entries.map(({ id }) => id)
    expect(ids(newestFirst(talk))).toEqual([
      'last',
      'review',
      'thread',
      'first',
    ])
    expect(timelineRows(talk).map(({ kind }) => kind)).toEqual([
      'comments',
      'entry',
      'entry',
      'comments',
    ])
  })

  it('keeps what was loaded before when something new comes', () => {
    const held = putBefore(
      { talk: [said('c'), said('d')], earlier: 'x' },
      { talk: [said('a'), said('b'), said('c')], earlier: null },
    )
    const ids = (part: typeof held) => part.talk.map(({ id }) => id)
    expect(ids(held)).toEqual(['a', 'b', 'c', 'd'])
    expect(
      ids(joinTalk(held, { talk: [said('d'), said('e')], earlier: 'y' })),
    ).toEqual(['a', 'b', 'c', 'd', 'e'])
    // Nothing in common: there may be a gap, so it isn't glued together.
    expect(joinTalk(held, { talk: [said('z')], earlier: 'y' })).toEqual({
      talk: [said('z')],
      earlier: 'y',
    })
  })
})

it('says what is missing', () => {
  const words = missingWords(
    { unread: ['threads', 'own_unsent_review'], more: 12 },
    'Harbor',
  )
  expect(words).toEqual([
    {
      text: "12 conversations on the code couldn't be loaded, so not all that was said is here.",
      help: 'there',
    },
    { text: "A review you began on Harbor isn't sent yet.", help: 'there' },
  ])
})

it('says once why an answer is old, and until when', () => {
  const problem = {
    code: 'rate_limited' as const,
    message: 'Too many requests.',
    retry_at: '2026-12-02T10:30:00Z',
  }
  const since = '2026-12-02T09:50:00Z'
  const old = answerWith({ late: { since, problem }, problems: [problem] })
  const now = Date.parse('2026-12-02T10:00:00Z')
  const texts = noticesOf(old, null, 'Harbor', now).map(({ text }) => text)
  expect(texts).toHaveLength(1)
  expect(texts[0]).toMatch(
    /^Harbor allows no more until .* This is from 10m ago\.$/,
  )
})

it('doesn’t say that all checks passed where some couldn’t be read', () => {
  const checks: Check[] = [{ id: '1', name: 'Build', state: 'passed' }]
  expect(summarizeChecks(checks, [])).toMatchObject({ tone: 'passed' })
  const part = summarizeChecks(checks, ['checks'])
  expect(part).toEqual({
    tone: 'waiting',
    text: 'Not all checks could be read',
  })
  const failed: Check = { id: '2', name: 'Test', state: 'failed' }
  expect(summarizeChecks([...checks, failed], ['checks']).text).toBe(
    '1 failed of 2 read',
  )
})

describe('text of others', () => {
  it('says what HTML says, and leaves code alone', () => {
    const source = [
      '<!-- Fill this in -->',
      '<details><summary>The log</summary>',
      '',
      'Use `<details>` and Array<string>.',
      '</details>',
      '<img width="4" alt="Quay" src="https://pics.example/q.png">',
      '```html',
      '<!-- kept -->',
      '```',
    ].join('\n')
    const text = readableMarkdown(source)
    expect(text).not.toContain('Fill this in')
    expect(text).toContain('**The log**')
    expect(text).toContain('`<details>` and Array<string>')
    expect(text).toContain('![Quay](<https://pics.example/q.png>)')
    expect(text).toContain('```html\n<!-- kept -->\n```')
  })

  it('shows the words of Atlassian’s format', () => {
    const paragraph = (text: string) => ({
      type: 'paragraph',
      content: [{ type: 'text', text }],
    })
    const doc = { type: 'doc', content: [paragraph('One'), paragraph('Two')] }
    expect(adfText(JSON.stringify(doc))).toBe('One\nTwo')
    expect(adfText('not JSON')).toBe('not JSON')
  })
})
