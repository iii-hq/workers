import { describe, expect, it } from 'vitest'
import type { Check, Item, ItemAnswer } from '../types'
import { menuGroups, primaryOf, waitLabel } from './allowed-actions'
import { summarizeChecks } from './checks'
import { act, answerWith, HEAD, NEWER, said } from './detail.fixtures'
import { joinTalk, putBefore } from './earlier-talk'
import { missingWords, noticesOf } from './notice-words'
import { outcomeOf as outcome } from './outcome'
import { adfText, readableMarkdown } from './readable-markdown'
import { reviewSteps, verdictsOf } from './review-steps'
import { beforeOf, withoutWords } from './said-since'
import { keepSeen, movedTo } from './seen-commit'
import { newestFirst, timelineRows } from './talk-order'

const LINE = { path: 'a.ts', new_line: 3, head_sha: HEAD }
const SENT = Date.parse('2026-12-01T09:59:30Z')
const outcomeOf = (facts: Omit<Parameters<typeof outcome>[0], 'at'>) =>
  outcome({ at: SENT, ...facts })
const METHOD = {
  needs: [
    {
      field: 'method',
      name: 'How',
      required: true,
      values: ['squash', 'merge'],
    },
  ],
}
const merge = act('merge', {
  ...METHOD,
  asks: true,
  blocked: { why: 'A review is missing.' },
})
const names = (groups: ReturnType<typeof menuGroups>) =>
  groups.map((group) => group.map(({ action }) => action))

describe('the main button', () => {
  it('keeps the order: how it ended, conflicts, ready, on its way, merge', () => {
    const can = [merge, act('ready'), act('stop_auto_merge')]
    const primary = (item: Parameters<typeof answerWith>[1], actions = can) =>
      primaryOf(answerWith({ can: actions }, item))
    const conflict = { state: 'conflict' as const }

    expect(primary({ state: { category: 'merged' }, merge: conflict })).toEqual(
      { kind: 'state' },
    )
    expect(primary({ state: { category: 'draft' }, merge: conflict })).toEqual({
      kind: 'conflicts',
    })
    expect(primary({ state: { category: 'draft' } })).toMatchObject({
      kind: 'action',
      action: { action: 'ready' },
    })
    expect(primary({})).toMatchObject({ kind: 'waits' })
    const waits = (merge: Item['merge'], can: ItemAnswer['can'] = []) =>
      waitLabel(answerWith({ can }, { merge }))
    expect(waits(null, [act('leave_queue')])).toBe('In the merge queue')
    const queue = { position: 2, state: 'queued' }
    expect(waits({ state: 'waiting', queue })).toBe('Queued (#2, waiting)')
    // Also for somebody who can't turn it off, and beside a conflict.
    const auto = { method: 'squash' }
    for (const state of ['blocked', 'conflict'] as const)
      expect(waits({ state, auto })).toBe('Auto-merge (squash and merge) is on')
    expect(primary({ merge: { state: 'blocked', auto } }, [merge])).toEqual({
      kind: 'waits',
    })
    // `waiting` is also for its checks, and that is no queue.
    const checks = { state: 'waiting' as const, name: 'blocked' }
    expect(waits(checks)).toBeNull()
    expect(
      primary({ merge: checks }, [merge, act('auto_merge', METHOD)]),
    ).toMatchObject({ does: 'turn-on-auto-merge' })
    // Grey with the reason where nothing else can be done about it.
    expect(primary({}, [merge])).toMatchObject({ kind: 'merge', does: 'merge' })
    expect(primary({}, [])).toBeNull()
  })

  it('lets the service merge it while something is missing', () => {
    const can = [merge, act('auto_merge', METHOD)]
    const check = (state: 'running' | 'passed') => ({
      can,
      checks: [{ id: state, name: state, state }],
    })
    const does = (...of: Parameters<typeof answerWith>) =>
      primaryOf(answerWith(...of))
    const blocked = { merge: { state: 'blocked' as const } }
    const ready = { merge: { state: 'ready' as const } }
    const auto = {
      does: 'turn-on-auto-merge',
      action: { action: 'auto_merge' },
    }
    expect(does(check('running'), blocked)).toMatchObject(auto)
    expect(does(check('passed'), blocked)).toMatchObject(auto)
    expect(does(check('passed'), ready)).toMatchObject({ does: 'merge' })
    expect(does({ can: [merge] }, blocked)).toMatchObject({ does: 'merge' })
    // An optional check is red: auto-merge would merge it at once.
    const optional = { id: 'x', name: 'x', state: 'failed' as const }
    expect(does({ can, checks: [optional] }, ready)).toMatchObject({
      does: 'merge',
    })
  })

  it('leaves out of the menu what has a place of its own', () => {
    const can = [
      merge,
      act('auto_merge'),
      act('revert'),
      act('watch'),
      act('close'),
      act('comment'),
      act('ready'),
      act('deploy'),
    ]
    expect(
      names(menuGroups(answerWith({ can }, { state: { category: 'draft' } }))),
    ).toEqual([['deploy'], ['close'], ['revert']])
  })
})

describe('a push while somebody reads', () => {
  const approve = (sha: string) =>
    act('approve', { input: { commit_sha: sha } })
  it('says of auto-merge and the queue what is so now', () => {
    const merge = (more: object) =>
      answerWith({}, { merge: { state: 'blocked', ...more } })
    const auto = { auto: { method: 'squash' } }
    expect(waitLabel(keepSeen(merge(auto), merge({})))).toBeNull()
    expect(waitLabel(keepSeen(merge({}), merge(auto)))).toContain('is on')
    const queue = { queue: { position: 2, state: 'queued' } }
    expect(waitLabel(keepSeen(merge(queue), merge({})))).toBeNull()
  })

  const seen = answerWith({ can: [approve(HEAD), act('close')], checks: [] })
  const branch = { head: 'winter', base: 'main', head_sha: NEWER }
  const latest = answerWith(
    {
      can: [
        approve(NEWER),
        act('update_branch', { input: { sha: NEWER } }),
        act('close'),
      ],
      talk: [said('new')],
    },
    { branch, state: { category: 'closed' } },
  )

  it('keeps the commit for actions, while the conversation goes on', () => {
    expect(movedTo(seen, latest)).toBe('head')
    const shown = keepSeen(seen, latest)
    expect(shown.item.branch?.head_sha).toBe(HEAD)
    expect(shown.can).toEqual([approve(HEAD), act('close')])
    expect(shown.talk).toHaveLength(1)
    expect(shown.item.state.category).toBe('closed')
  })

  it('takes an edit for no commit, also when the text names one', () => {
    const edit = (was: string) => act('edit', { input: { number: 12, was } })
    const now = edit(`Reviewed at ${NEWER}, all good.`)
    const shown = keepSeen(
      answerWith({ can: [edit(`Reviewed at ${HEAD}.`)] }),
      answerWith({ can: [now] }, { branch }),
    )
    expect(shown.can).toEqual([now])
  })

  it('notices another base as well', () => {
    const base = { head: 'winter', base: 'trunk', head_sha: HEAD }
    expect(movedTo(seen, answerWith({}, { branch: base }))).toBe('base')
    expect(movedTo(seen, answerWith())).toBeNull()
  })
})

describe('what became of a write', () => {
  const close = act('close')
  const before = answerWith()
  const closed = answerWith({}, { state: { category: 'closed' } })
  const lost = { code: 'timeout', message: 'No answer in 30 seconds.' }
  const became = (
    after: typeof before | null,
    failure: unknown,
    extra: Record<string, unknown> = {},
  ) =>
    outcomeOf({
      action: close,
      extra,
      before: beforeOf(before),
      after,
      failure,
      me: 'mira',
    })

  it('looks after a timeout, and says when it is not known', () => {
    expect(became(closed, lost).became).toBe('done')
    expect(became(before, lost)).toMatchObject({ became: 'unsure' })
    expect(became(before, lost).text).toContain('may have been done')
    expect(became(null, lost).became).toBe('unsure')
  })

  it('tells a refusal from what was done all the same', () => {
    const refusal = { code: 'forbidden', message: 'You may not close it.' }
    expect(became(before, refusal)).toMatchObject({ became: 'refused' })
    expect(became(before, refusal).text).not.toMatch(/sign in/i)
    expect(became(closed, refusal).became).toBe('done')
  })

  it('says what was not sent only when that is sure', () => {
    const review = act('review', {
      needs: [{ field: 'body', name: 'Review', required: false }],
    })
    const answered = (said: object, after = before) =>
      outcomeOf({
        action: review,
        extra: { body: 'Good' },
        before: beforeOf(before),
        after,
        failure: null,
        said,
      })
    expect(answered({ unchanged: true }).note).toBe('missing')
    // A sentence beside it says that it ended well.
    expect(answered({ note: 'It was slow.' }).note).toBeUndefined()
  })

  it('takes only what this person has said since for theirs', () => {
    const review = act('review', {
      needs: [
        { field: 'body', name: 'Review', required: false },
        {
          field: 'comments',
          name: 'Comments',
          required: false,
          of: 'line_comments',
        },
      ],
    })
    const on = { path: 'a.ts', new_line: 2, head_sha: HEAD }
    const at = (id: string, more = {}) =>
      said(id, { body: { markup: 'markdown', value: 'Good' }, on, ...more })
    const later = (talk: ReturnType<typeof said>[], more = {}) =>
      answerWith({ talk, ...more })
    const sent = (
      then: ItemAnswer,
      extra: object = { body: 'Good' },
      failure: unknown = lost,
      me: string | null = 'mira',
    ) =>
      outcomeOf({
        action: review,
        extra: extra as Record<string, unknown>,
        before: beforeOf(before),
        after: then,
        failure,
        me,
      }).became
    expect(sent(later([at('mine', { on: null })]))).toBe('done')
    const other = at('other', {
      on: null,
      who: { id: 'bo', name: 'Bo' },
    })
    expect(sent(later([other]))).toBe('unsure')
    // Who is signed in isn't known: then neither is whose words these are.
    expect(sent(later([at('mine', { on: null })]), undefined, lost, null)).toBe(
      'unsure',
    )
    // Refused, though the same words were said a moment ago.
    const refused = { code: 'forbidden', message: 'No.' }
    expect(sent(later([at('mine', { on: null })]), undefined, refused)).toBe(
      'refused',
    )
    // Two alike on one line, and only one of them arrived.
    const twice = { comments: [1, 2].map(() => ({ on, body: 'Good' })) }
    expect(sent(later([at('one')]), twice)).toBe('unsure')
    expect(sent(later([at('one'), at('two')]), twice)).toBe('done')
  })

  it('never takes half of it for done', () => {
    const half = new Error(
      'half_done: It is a draft now, the label is not set.',
    )
    expect(became(before, half)).toMatchObject({
      became: 'refused',
      text: 'Only a part of it was done: It is a draft now, the label is not set.',
    })
  })

  it('looks for words only where they were said', () => {
    const at = (id: string, more = {}) =>
      said(id, { body: { markup: 'markdown', value: 'Done' }, ...more })
    const thread = (id: string, replies: ReturnType<typeof said>[] = []) =>
      said(id, { kind: 'thread', on: LINE, replies })
    const was = answerWith({ talk: [thread('a'), thread('b')] })
    const sent = (
      talk: ReturnType<typeof said>[],
      about?: string,
      from = was,
    ) =>
      outcomeOf({
        action: act('comment'),
        extra: { body: 'Done' },
        before: beforeOf(from),
        after: answerWith({ talk }),
        failure: lost,
        about,
        me: 'mira',
      }).became
    const inB = [thread('a'), thread('b', [at('new')])]
    expect(sent(inB, 'a')).toBe('unsure')
    expect(sent(inB, 'b')).toBe('done')
    // Neither an answer nor a comment on a line is a plain comment.
    expect(sent(inB)).toBe('unsure')
    expect(sent([at('new', { on: LINE })])).toBe('unsure')
    expect(sent([at('new')])).toBe('done')
    // One from before that wasn't there to be compared with.
    const older = at('old', { at: '2026-11-01T10:00:00Z' })
    expect(sent([older])).toBe('unsure')
    const partly = answerWith({ unread: ['comments'] })
    expect(sent([older], undefined, partly)).toBe('unsure')
    expect(sent([at('new')], undefined, partly)).toBe('done')
    // Too many threads to read say nothing about a plain comment.
    const many = answerWith({ unread: ['threads'] })
    expect(sent([at('new')], undefined, many)).toBe('done')
    // Only the start of a long one comes back.
    const start = { markup: 'markdown', value: 'Do…', cut: true }
    expect(sent([at('new', { body: start })])).toBe('done')
  })

  it('knows a comment on a line that a push has moved', () => {
    const review = act('comment', {
      needs: [{ field: 'on', name: 'Line', required: false, of: 'line' }],
    })
    const at = (on: object) =>
      outcomeOf({
        action: review,
        extra: { body: 'Done', on: LINE },
        before: beforeOf(before),
        after: answerWith({
          talk: [
            said('new', {
              kind: 'thread',
              body: { markup: 'markdown', value: 'Done' },
              on: { ...LINE, ...on },
            }),
          ],
        }),
        failure: lost,
        me: 'mira',
      }).became
    expect(at({ new_line: 8 })).toBe('unsure')
    expect(at({ new_line: 8, head_sha: NEWER })).toBe('done')
    expect(at({ path: 'b.ts', head_sha: NEWER })).toBe('unsure')
  })

  it('believes the item when the second step went well all the same', () => {
    const note = { markup: 'markdown', value: 'Not needed' }
    const both = answerWith(
      { talk: [said('new', { body: note })] },
      { state: { category: 'closed' } },
    )
    const half = { code: 'half_done', message: 'The comment may be there.' }
    const extra = { comment: 'Not needed' }
    expect(became(both, half, extra)).toMatchObject({
      became: 'done',
      note: 'posted',
    })
    expect(became(closed, half, extra).became).toBe('unsure')
    // It couldn't be read again, or only as it was before.
    expect(became(null, half, extra).became).toBe('unsure')
    expect(became(before, half, extra).became).toBe('unsure')
  })

  it('knows that a thread is open again, also when nothing is said of it', () => {
    const item = (resolved?: boolean) =>
      answerWith({ talk: [said('a', { kind: 'thread', resolved })] })
    const opened = (then: ReturnType<typeof answerWith>) =>
      outcomeOf({
        action: act('resolve', { input: { resolved: false } }),
        extra: {},
        before: beforeOf(item(true)),
        after: then,
        failure: lost,
        about: 'a',
      }).became
    expect(opened(item())).toBe('done')
    expect(opened(item(true))).toBe('unsure')
  })

  it.each(['resolved', 'resolve'])(
    'never takes a refused “Resolve” for done: %s',
    (field) => {
      const refused = { code: 'forbidden', message: 'No.' }
      const item = (resolved: boolean) =>
        answerWith({ talk: [said('a', { kind: 'thread', resolved })] })
      const became = (after: ReturnType<typeof answerWith>) =>
        outcomeOf({
          action: act('resolve', { input: { [field]: true } }),
          extra: {},
          before: beforeOf(item(false)),
          after,
          failure: refused,
          about: 'a',
        }).became
      expect(became(item(false))).toBe('refused')
      expect(became(item(true))).toBe('done')
    },
  )

  it.each(['body', 'description'])(
    'looks for a saved text by the service’s own name for it: %s',
    (field) => {
      const needs = ['title', field].map((name) => ({
        field: name,
        name,
        required: false,
      }))
      const became = (value: string) =>
        outcomeOf({
          action: act('edit', { needs }),
          extra: { [field]: 'New words' },
          before: beforeOf(answerWith()),
          after: answerWith({ body: { markup: 'markdown', value } }),
          failure: lost,
        }).became
      expect(became('New words')).toBe('done')
      expect(became('Old words')).toBe('unsure')
    },
  )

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

  it('says it when one failed that nothing depends on', () => {
    const checks: Check[] = [
      { id: '1', name: 'Build', state: 'passed' },
      { id: '2', name: 'Preview', state: 'failed', optional: true },
    ]
    expect(summarizeChecks(checks, [])).toEqual({
      tone: 'passed',
      text: 'Passed, 1 failed that may',
    })
  })

  it('merges at once only when the checks are known', () => {
    const does = (more: Parameters<typeof answerWith>[0]) => {
      const can = [act('merge', METHOD), act('auto_merge', METHOD)]
      const primary = primaryOf(answerWith({ can, ...more }))
      return primary?.kind === 'merge' ? primary.does : primary
    }
    const checks: Check[] = [{ id: '1', name: 'Build', state: 'passed' }]
    expect(does({ checks })).toBe('merge')
    expect(does({ checks: [] })).toBe('merge')
    expect(does({ checks, unread: ['checks'] })).toBe('turn-on-auto-merge')
    expect(does({ checks: [], unread: ['checks'] })).toBe('turn-on-auto-merge')
  })

  it('says why where the worker does, though the end is open', () => {
    const { became, text } = outcomeOf({
      action: act('edit'),
      extra: { title: 'New' },
      before: beforeOf(answerWith()),
      after: answerWith(),
      failure: { code: 'unclear', message: 'It answered HTTP 403: No.' },
    })
    expect(became).toBe('unsure')
    expect(text).toBe(
      "“Save” failed: It answered HTTP 403: No. It doesn't show here, but it may have been done all the same. Look again before you repeat it.",
    )
  })

  it('leaves it open whether it was closed when only the comment shows', () => {
    const words = said('new', {
      who: { id: 'mira', name: 'Mira Holt' },
      body: { markup: 'markdown', value: 'Not needed' },
    })
    const ended = (failure: object) =>
      outcomeOf({
        action: act('close'),
        extra: { comment: 'Not needed' },
        before: beforeOf(answerWith()),
        after: answerWith({ talk: [words] }),
        failure,
        me: 'mira',
      })
    const lost = { code: 'timeout', message: 'No answer.' }
    expect(ended(lost)).toMatchObject({ became: 'unsure', note: 'posted' })
    const no = { code: 'forbidden', message: 'No.' }
    expect(ended(no)).toMatchObject({ became: 'refused', note: 'posted' })
  })

  it('takes a comment in the answer for no sentence', () => {
    const { text } = outcomeOf({
      action: act('comment'),
      extra: { body: 'Good' },
      before: beforeOf(answerWith()),
      after: answerWith(),
      failure: null,
      said: { note: { id: 7, body: 'Good' } },
    })
    expect(text).toBe('The comment is posted.')
  })

  it('says how a merge ended, which can be a queue', () => {
    const after = {
      merged: answerWith({}, { state: { category: 'merged' } }),
      queued: answerWith({ can: [act('leave_queue')] }),
      waits: answerWith({ can: [act('stop_auto_merge')] }),
      open: answerWith({ can: [merge] }),
    }
    const ended = (
      action: string,
      then: typeof before,
      failure: unknown = null,
    ) =>
      outcomeOf({
        action: act(action),
        extra: { method: 'squash' },
        before: beforeOf(before),
        after: then,
        failure,
      })
    expect(ended('merge', after.merged).text).toBe('It is merged.')
    expect(ended('merge', after.queued).text).toBe('It is in the merge queue.')
    expect(ended('merge', after.open).text).toContain('doesn’t show as merged')
    expect(ended('auto_merge', after.waits).text).toBe('Auto-merge is on.')
    // It was ready by then, so it went in at once.
    expect(ended('auto_merge', after.merged).text).toBe('It is merged.')
    expect(ended('merge', after.queued, lost).became).toBe('done')
    expect(ended('auto_merge', after.open).text).toContain('doesn’t show here')
    // Its checks run: not merged, and in no queue.
    const runs = answerWith(
      { can: [merge] },
      { merge: { state: 'waiting', name: 'blocked' } },
    )
    expect(ended('merge', runs, lost).became).toBe('unsure')
    expect(ended('merge', after.open, lost).became).toBe('unsure')
    expect(ended('auto_merge', after.open, lost).became).toBe('unsure')
    const no = { code: 'invalid', message: 'gh exited 1' }
    expect(ended('merge', after.open, no)).toMatchObject({ became: 'refused' })
    expect(ended('merge', after.open, no).text).toContain('write access')
  })

  it('doesn’t take a merge for having left the queue', () => {
    const merged = answerWith({}, { state: { category: 'merged' } })
    const leave = outcomeOf({
      action: act('leave_queue'),
      extra: {},
      before: beforeOf(before),
      after: merged,
      failure: lost,
    })
    expect(leave).toMatchObject({ became: 'refused' })
    expect(leave.text).toContain('it is merged')
  })

  it('says which of a comment and the closing happened', () => {
    const failure = { code: 'invalid', message: 'The service said no.' }
    const body = { markup: 'markdown', value: 'Not needed' }
    const extra = { comment: 'Not needed' }
    const posted = answerWith({ talk: [said('mine', { body })] })
    expect(became(posted, failure, extra)).toMatchObject({
      became: 'refused',
      note: 'posted',
    })
    expect(became(closed, failure, extra)).toMatchObject({
      became: 'done',
      note: 'missing',
    })
  })

  it('keeps a comment from going out twice when only its half was done', () => {
    const comment = act('comment', {
      needs: [{ field: 'body', name: 'Comment', required: true }],
    })
    const half = { code: 'half_done', message: 'The thread stays open.' }
    const of = (after: typeof before | null) =>
      outcomeOf({
        action: comment,
        extra: { body: 'Words of mine' },
        before: beforeOf(before),
        after,
        failure: half,
        me: 'mira',
      })
    for (const after of [before, null])
      expect(of(after)).toMatchObject({ became: 'unsure', note: 'unknown' })
    // There after all: its box is emptied, and the rest is said.
    const there = of(answerWith({ talk: [said('mine')] }))
    expect(there).toMatchObject({ became: 'refused', note: 'posted' })
    expect(there.text).toContain('The thread stays open.')
  })

  it('says what became of a text somebody else has changed', () => {
    const failure = { code: 'changed', message: 'It is not what `was` says.' }
    const of = (
      action: ReturnType<typeof act>,
      after: typeof before | null,
      extra = {},
    ) => outcomeOf({ action, extra, before: beforeOf(before), after, failure })
    const edit = act('edit')
    const mine = { body: 'Mine.' }
    expect(of(edit, before, mine)).toMatchObject({ became: 'refused' })
    expect(of(edit, before, mine).text).toContain('It is still here.')
    expect(of(edit, null, mine).text).toContain('refresh first')
    // Saved before, and the answer got lost.
    const there = answerWith({ body: { markup: 'markdown', value: 'Mine.' } })
    expect(of(edit, there, mine)).toEqual({
      became: 'done',
      text: 'It says that already.',
    })
    expect(of(act('delete'), before).text).toContain('nothing was done')
  })

  it('asks again when the commit has moved', () => {
    const moved = { code: 'head_moved', message: 'The newest is bbbbbbb.' }
    expect(became(before, moved).became).toBe('moved')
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

describe('a review', () => {
  const comment = {
    id: 'one',
    on: { path: 'a.ts', new_line: 3, head_sha: HEAD },
    body: 'Why?',
  }
  const lines = {
    field: 'comments',
    name: 'On lines',
    required: false,
    of: 'line_comments' as const,
  }
  const event = {
    field: 'event',
    name: 'What',
    required: true,
    values: ['comment'],
  }
  const review = act('review', {
    choices: [{ id: 'comment', name: 'Comment' }],
    needs: [event, { field: 'body', name: 'Review', required: false }, lines],
  })
  const approve = act('approve')

  it('goes as one where the service takes the lines with it', () => {
    const can = [review, approve]
    const [plain, approval] = verdictsOf(can)
    const together = { on: comment.on, body: 'Why?' }
    expect(reviewSteps(can, plain, 'Look', [comment])).toEqual([
      {
        action: review,
        extra: { event: 'comment', body: 'Look', comments: [together] },
        sent: ['one'],
      },
    ])
    expect(
      reviewSteps(can, approval, '', [comment]).map(({ action }) => action),
    ).toEqual([review, approve])
  })

  describe('that can approve by itself', () => {
    const text = { field: 'body', name: 'Review', required: false }
    const able = act('review', {
      choices: [
        { id: 'comment', name: 'Comment', needs: [text] },
        {
          id: 'approve',
          name: 'Approve',
          input: { approve: true, sha: HEAD },
          needs: [text],
        },
      ],
      needs: [lines],
    })

    it('approves together with the words and the comments on lines', () => {
      const can = [able, approve]
      const verdicts = verdictsOf(can)
      // One of the two ways to approve.
      expect(verdicts.map(({ id }) => id)).toEqual(['comment', 'approve'])
      const [plain, approval] = verdicts
      expect(plain.action).toMatchObject({
        action: 'review',
        input: { number: 12 },
      })
      expect(plain.action.input).not.toHaveProperty('approve')

      const steps = reviewSteps(can, approval, 'Good', [comment])
      expect(steps).toHaveLength(1)
      expect(steps[0].extra).toEqual({
        body: 'Good',
        comments: [{ on: comment.on, body: 'Why?' }],
      })
      // In the input itself, so that a question on the way can't lose it.
      expect(steps[0].action).toMatchObject({
        action: 'approve',
        function_id: 'made-up::review',
        input: { number: 12, approve: true, sha: HEAD },
      })
      expect(reviewSteps(can, approval, '', [])).toMatchObject([
        { action: { input: { approve: true } }, extra: {} },
      ])
    })

    it('never approves a commit nobody has seen', () => {
      const at = (sha: string, can: ItemAnswer['can']) =>
        answerWith(
          { can },
          {
            branch: { head: 'winter', base: 'main', head_sha: sha },
          },
        )
      const newer = {
        ...able,
        choices: able.choices?.map((choice) =>
          choice.input
            ? { ...choice, input: { approve: true, sha: NEWER } }
            : choice,
        ),
      }
      const approval = (seen: ItemAnswer) =>
        verdictsOf(keepSeen(seen, at(NEWER, [newer])).can).find(
          ({ id }) => id === 'approve',
        )
      expect(approval(at(HEAD, [able]))?.action.input).toMatchObject({
        sha: HEAD,
      })
      // It couldn't be approved then: it can once the commit is loaded.
      const plain = { ...able, choices: able.choices?.slice(0, 1) }
      expect(approval(at(HEAD, [plain]))).toBeUndefined()
    })

    it('says what is there when the approval failed after the comments', () => {
      const [, { action }] = verdictsOf([able])
      const words = said('new', {
        who: { id: 'mira', name: 'Mira Holt' },
        body: { markup: 'markdown', value: 'Good' },
      })
      const became = (code: string) =>
        outcomeOf({
          action,
          extra: { body: 'Good' },
          before: beforeOf(answerWith()),
          after: answerWith({ talk: [words], can: [able] }),
          failure: { code, message: 'No.' },
          me: 'mira',
        })
      // `posted`: they leave their box and don't go out a second time.
      expect(became('half_done')).toMatchObject({
        became: 'refused',
        note: 'posted',
      })
      expect(became('timeout')).toMatchObject({
        became: 'unsure',
        note: 'posted',
      })
    })

    it('approves alone while reviews are blocked, and sends nothing else', () => {
      const can = [{ ...able, blocked: { why: 'It is locked.' } }, approve]
      const verdict = verdictsOf(can)[1]
      expect(reviewSteps(can, verdict, 'Good', [comment])).toEqual([
        { action: approve, extra: {}, sent: [] },
      ])
    })

    it('leaves the plain approval while reviews are blocked', () => {
      const blocked = { ...able, blocked: { why: 'It is locked.' } }
      const verdicts = verdictsOf([blocked, approve])
      expect(verdicts.map(({ action }) => action.function_id)).toEqual([
        'made-up::review',
        'made-up::approve',
      ])
      expect(verdictsOf([blocked]).map(({ id }) => id)).toEqual([
        'comment',
        'approve',
      ])
    })

    it('is done only once the approval shows', () => {
      const [, { action }] = verdictsOf([able])
      const words = said('new', {
        who: { id: 'mira', name: 'Mira Holt' },
        body: { markup: 'markdown', value: 'Good' },
      })
      const became = (can: ItemAnswer['can']) =>
        outcomeOf({
          action,
          extra: { body: 'Good' },
          before: beforeOf(answerWith()),
          after: answerWith({ talk: [words], can }),
          failure: { code: 'timeout', message: 'No answer in 30 seconds.' },
          me: 'mira',
        }).became
      expect(became([act('unapprove')])).toBe('done')
      expect(became([able])).toBe('unsure')
    })
  })

  it('goes line by line elsewhere, the verdict last', () => {
    const on = {
      field: 'on',
      name: 'Line',
      required: false,
      of: 'line' as const,
    }
    const body = { field: 'body', name: 'Comment', required: true }
    const say = act('comment', { needs: [body, on] })
    const can = [say, approve]
    expect(reviewSteps(can, verdictsOf(can)[0], '', [comment])).toEqual([
      { action: say, extra: { on: comment.on, body: 'Why?' }, sent: ['one'] },
      { action: approve, extra: {}, sent: [] },
    ])
  })

  it('asks for changes also without a summary, after the lines', () => {
    const on = {
      field: 'on',
      name: 'Line',
      required: false,
      of: 'line' as const,
    }
    const body = { field: 'body', name: 'Comment', required: true }
    const verdict = act('review', {
      choices: [
        { id: 'comment', name: 'Comment' },
        { id: 'request_changes', name: 'Ask for changes' },
      ],
      needs: [{ ...event, values: ['comment', 'request_changes'] }],
    })
    const can = [act('comment', { needs: [body, on] }), verdict]
    const [plain, changes] = verdictsOf(can)
    const names = (one: typeof plain) =>
      reviewSteps(can, one, '', [comment]).map(({ extra }) => extra.event)
    expect(names(plain)).toEqual([undefined])
    expect(names(changes)).toEqual([undefined, 'request_changes'])
  })

  it('leaves out the words and the lines that are there', () => {
    const extra = {
      event: 'comment',
      body: 'Good',
      comments: [{ on: comment.on, body: 'Why?' }],
    }
    expect(withoutWords(review, extra)).toEqual({ event: 'comment', body: '' })
  })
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

  it.each([
    [
      'Fix (<a href="https://o.example/a|b"><b>#4</b></a>) <code>&lt;b&gt; b1234567</code>',
      'Fix ([#4](https://o.example/a%7Cb)) ``<b> b1234567``',
    ],
    [
      'Look!<a href="https://o.example">[docs]</a>',
      'Look\\![\\[docs\\]](https://o.example)',
    ],
    ['<code><a href="https://o.example">it&#39;s</a></code>', "``it's``"],
    ['<code>a</code><code>b</code>`c`', '``a`` ``b`` `c`'],
    ['<summary><code>#12</code> log</summary>', '\n\n**``#12`` log**\n\n'],
    [
      '<pre><code>one\n&lt;b&gt; #12\n</code></pre>',
      '\n\n```\none\n<b> #12\n```\n\n',
    ],
    // Only its words: a picture in a link, no address, a pipe in a cell.
    [
      '<a href="https://o.example"><img alt="Quay" src="q.png"></a>',
      '![Quay](<q.png>)',
    ],
    ['<a name="x">href="https://o.example"</a>', 'href="https://o.example"'],
    ['<code>a &#124; b</code>', 'a &#124; b'],
  ])('keeps links and code that were written as HTML: %s', (html, markdown) => {
    expect(readableMarkdown(html)).toBe(markdown)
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
