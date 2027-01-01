import { describe, expect, it } from 'vitest'
import type { NeedItem } from '@/lib/backend/needs-you'
import type { Conversation } from '@/types/chat'
import {
  changesRow,
  goOnRows,
  hasUsedChats,
  joinPutAway,
  type LeftOffRow,
  type NewChatRow,
  newChatRows,
  type PullRow,
  parsePutAway,
  type SuggestedRow,
  waitingRows,
} from './new-chat-rows'

const chat = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  title: `Title of ${id}`,
  model: null,
  status: 'done',
  started: true,
  messages: [],
  createdAt: 1,
  updatedAt: 10,
  ...more,
})
const away = (...rows: NewChatRow[]) =>
  Object.fromEntries(rows.map((row) => [row.key, 1]))
const NONE: ReadonlySet<string> = new Set()
const waiting = (
  conversations: Conversation[],
  more: Partial<Parameters<typeof waitingRows>[0]> = {},
) =>
  waitingRows({
    conversations,
    needs: [],
    finishedUnseen: NONE,
    seenFailures: NONE,
    inSight: NONE,
    ...more,
  })
const seen = (rows: { kind: string; chatId?: string }[]) =>
  rows.map((row) => `${row.kind} ${row.chatId}`)

const failed = { status: 'error' } as const
const asks = { statusReason: 'awaiting answer' }
const approval = (id: string, sessionId: string, rootId = sessionId) => ({
  id,
  sessionId,
  rootId,
  need: 'approval' as const,
  inRoot: true,
  since: Number(id.split(':')[1]),
})

describe('what waits', () => {
  it('puts what holds an agent up first, then the newest', () => {
    const rows = waiting(
      [
        chat('read'),
        chat('finished'),
        chat('failed', failed),
        chat('run', { ...failed, kind: 'automation' }),
        chat('asks-before', { ...asks, updatedAt: 20 }),
        chat('asks-now', { ...asks, updatedAt: 30 }),
        chat('held', { status: 'working', needsYou: 'approval' }),
        chat('busy', { status: 'working' }),
      ],
      {
        needs: [approval('one:40', 'held')],
        finishedUnseen: new Set(['finished']),
      },
    )
    // Its age is the request's, not the turn's.
    expect(rows[0].at).toBe(40)
    expect(seen(rows)).toEqual([
      'approval held',
      'question asks-now',
      'question asks-before',
      'run-failed run',
      'failed failed',
      'finished finished',
    ])
  })

  it('says nothing about what was read, stopped, or went well by itself', () => {
    const rows = waiting(
      [
        chat('looked-at', failed),
        chat('stopped', { statusReason: 'stopped' }),
        chat('run', { kind: 'automation' }),
      ],
      {
        seenFailures: new Set(['looked-at']),
        finishedUnseen: new Set(['stopped', 'run']),
      },
    )
    expect(rows).toEqual([])
  })

  it('names the chat of a sub-agent that needs somebody, once', () => {
    const rows = waiting(
      [
        chat('main', { status: 'working', needsYou: 'approval' }),
        chat('child', { ...asks, parentId: 'main' }),
        chat('failed-child', { ...failed, parentId: 'main' }),
      ],
      // A sub-agent the list has not read yet is found by its root.
      { needs: [approval('a:9', 'unread', 'main')] },
    )
    expect(rows.map((row) => row.title)).toEqual([
      'Title of main',
      'Title of main',
    ])
    expect(seen(newChatRows(rows, [], {}).rows)).toEqual(['approval main'])
    // Put away, it hides neither the question behind it nor a later request.
    expect(seen(newChatRows(rows, [], away(rows[0])).rows)).toEqual([
      'question child',
    ])
  })

  it('takes a question to the chat that asks, the only place to answer it', () => {
    const chats = [chat('main'), chat('child', { parentId: 'main' })]
    const question = {
      ...approval('q:5', 'child', 'main'),
      need: 'input' as const,
      inRoot: false,
    }
    const of = (item: NeedItem, ...inSight: string[]) =>
      waiting(chats, { needs: [item], inSight: new Set(inSight) })
    expect(of(question)).toMatchObject([
      { chatId: 'child', rootId: 'main', title: 'Title of main' },
    ])
    // The chat above it is open: the card is not in it.
    expect(of(question, 'main')).toHaveLength(1)
    expect(of(question, 'child')).toEqual([])
    // So is a card of the sub-agent's own harness that asks for permission.
    const card = { ...question, need: 'approval' as const }
    expect(of(card)).toMatchObject([{ kind: 'approval', chatId: 'child' }])
    expect(of(card, 'main')).toHaveLength(1)
    // What the gate holds shows in both.
    const held = { ...card, inRoot: true }
    expect(of(held)).toMatchObject([{ chatId: 'main' }])
    expect(of(held, 'main')).toEqual([])
    expect(of(held, 'child')).toEqual([])
  })

  it('says nothing of a question until the harness was asked', () => {
    const chats = [chat('a', asks), chat('b', failed)]
    expect(seen(waiting(chats, { needs: undefined }))).toEqual(['failed b'])
    const question = {
      ...approval('q:5', 'a'),
      need: 'input' as const,
      inRoot: false,
    }
    expect(seen(waiting(chats, { needs: [question] }))).toEqual([
      'question a',
      'failed b',
    ])
  })

  it('leaves out drafts, test runs, side chats, lost children and what is in sight', () => {
    const rows = waiting(
      [
        chat('draft', { ...asks, draft: true }),
        chat('test', { ...asks, kind: 'e2e' }),
        chat('side', { ...asks, sessionMetadata: { side_chat_of: 'main' } }),
        chat('orphan', { ...asks, parentId: 'gone' }),
        chat('loop', { ...asks, parentId: 'loop' }),
        chat('open', asks),
      ],
      { inSight: new Set(['open']) },
    )
    expect(rows).toEqual([])
  })
})

describe('the rows that show', () => {
  const four = waiting(
    ['a', 'b', 'c', 'd', 'e'].map((id, i) =>
      chat(id, { ...asks, updatedAt: 50 - i }),
    ),
  )
  const changes: LeftOffRow = {
    group: 'left-off',
    kind: 'changes',
    key: 'changes:/work/shop',
    title: 'shop',
    at: 7,
    count: 12,
  }

  it('gives what waits the room, and counts what found none', () => {
    const shown = newChatRows(four, [changes], {}, 4)
    expect(seen(shown.rows)).toEqual(
      ['a', 'b', 'c', 'd'].map((id) => `question ${id}`),
    )
    expect(shown.more).toBe(1)
    expect(newChatRows(four.slice(0, 1), [changes], {}, 4)).toMatchObject({
      rows: [{ kind: 'question' }, { kind: 'changes' }],
      more: 0,
    })
  })

  it('brings one put away back only when something new happens in it', () => {
    const gone = away(four[0])
    expect(newChatRows(four.slice(0, 1), [], gone, 4).rows).toEqual([])
    const again = waiting([chat('a', { ...asks, updatedAt: 51 })])
    expect(newChatRows(again, [], gone, 4).rows).toHaveLength(1)
  })

  it('moves the next one up when one is put away', () => {
    const shown = newChatRows(four, [], away(four[1]), 4)
    expect(seen(shown.rows)).toEqual(
      ['a', 'c', 'd', 'e'].map((id) => `question ${id}`),
    )
    expect(shown.more).toBe(0)
  })

  it('is another row when the chat needs another thing', () => {
    const chats = [chat('a', { status: 'working' })]
    const of = (...ids: string[]) =>
      waiting(chats, { needs: ids.map((id) => approval(id, 'a')) })
    const gone = away(...of('ask-1:5'))
    expect(newChatRows(of('ask-1:5'), [], gone).rows).toEqual([])
    expect(newChatRows(of('ask-1:5', 'ask-2:9'), [], gone).rows).toHaveLength(1)
    // The same id, asked again.
    expect(newChatRows(of('ask-1:8'), [], gone).rows).toHaveLength(1)
  })

  it('shows one pull request for each reason, after what holds a chat up', () => {
    const pull = (key: string, kind: PullRow['kind']): PullRow => ({
      group: 'waiting',
      kind,
      key,
      title: key,
      at: 1,
      url: 'https://github.com/acme/shop/pull/1',
    })
    const pulls = [
      pull('r1', 'pull-review'),
      pull('c1', 'pull-checks'),
      pull('c2', 'pull-checks'),
      pull('c3', 'pull-checks'),
    ]
    const chats = waiting([chat('asks', asks), chat('read')], {
      finishedUnseen: new Set(['read']),
    })
    const shown = (putAway = {}, limit = 5, hasMore = false) =>
      newChatRows(chats, [changes], putAway, limit, { rows: pulls, hasMore })
    expect(
      shown().rows.map((row) =>
        'others' in row ? `${row.key} ${row.others}` : row.kind,
      ),
    ).toEqual(['question', 'c1 2', 'pull-review', 'finished', 'changes'])
    // Put away, the next one of that reason takes its place.
    expect(shown({ c1: 1 }).rows[1]).toMatchObject({ key: 'c2', others: '1' })
    expect(shown({}, 5, true).rows[1]).toMatchObject({ others: '2+' })
    // What found no room is counted for chats, which the list has.
    expect(shown({}, 2).more).toBe(1)
  })

  it('offers one suggestion at most, last, and only where there is room', () => {
    const help = (key: string): SuggestedRow => ({
      group: 'suggested',
      kind: 'schedule',
      key,
      title: key,
      at: 0,
    })
    const shown = (putAway = {}, limit = 4) =>
      newChatRows(four.slice(0, 2), [changes], putAway, limit, undefined, [
        help('s1'),
        help('s2'),
      ]).rows.map((row) => (row.group === 'suggested' ? row.key : row.kind))
    expect(shown()).toEqual(['question', 'question', 'changes', 's1'])
    expect(shown({ s1: 1 }).at(-1)).toBe('s2')
    expect(shown({}, 3)).not.toContain('s1')
    // A chat that has a row already gets no second one.
    const goesOn = { ...help('go'), kind: 'go-on' as const, chatId: 'a' }
    const { rows } = newChatRows(four.slice(0, 2), [], {}, 4, undefined, [
      goesOn,
    ])
    expect(rows).toHaveLength(2)
  })

  it('is not brought back by a rename', () => {
    const before = chat('a', { ...asks, statusChangedAt: 5 })
    const renamed = {
      ...before,
      title: 'New name',
      updatedAt: 99,
      serverStatusUpdatedAt: 99,
    }
    expect(
      newChatRows(waiting([renamed]), [], away(...waiting([before]))).rows,
    ).toEqual([])
  })

  it('joins what two devices put away, whatever their clocks say', () => {
    const mine = { a: 900 }
    const theirs = { b: 1 }
    expect(joinPutAway(mine, theirs)).toEqual({ a: 900, b: 1 })
    const ahead = joinPutAway({ far: 9e15 }, {}).far
    expect(ahead).toBeLessThanOrEqual(Date.now())
    const many = Object.fromEntries(
      Array.from({ length: 205 }, (_, i) => [`k${i}`, i]),
    )
    const kept = joinPutAway(many, {})
    expect(Object.keys(kept)).toHaveLength(200)
    expect(kept).not.toHaveProperty('k4')
    expect(kept).toHaveProperty('k204')
  })

  it('reads only what is an entry', () => {
    const raw = { good: 1, text: 'x', none: null, ['k'.repeat(201)]: 1 }
    expect(parsePutAway(raw)).toEqual({ good: 1 })
    for (const other of [null, 'x', [1], 3]) {
      expect(parsePutAway(other)).toEqual({})
    }
  })
})

describe('uncommitted changes', () => {
  const file = { path: 'a.ts', status: 'modified', added: 1, removed: 0 }
  const git = (added: number, changed = 1) =>
    ({ branch: 'main', changed, files: [{ ...file, added }] }) as never

  it('names the project and its branch', () => {
    expect(changesRow('/work/shop', git(1))).toMatchObject({
      title: 'shop · main',
      count: 1,
    })
    expect(changesRow('/work/shop', git(1, 0))).toBeNull()
    expect(changesRow('/work/shop', null)).toBeNull()
  })

  it('is another row once the changes are others', () => {
    const key = changesRow('/work/shop', git(1))?.key
    expect(changesRow('/work/shop', git(1))?.key).toBe(key)
    expect(changesRow('/work/shop', git(2))?.key).not.toBe(key)
    expect(key).not.toContain('shop')
  })
})

it('says that a chat can go on once its limit is over, not while it does so itself', () => {
  const NOW = 1_000_000_000
  const MINUTE = 60_000
  const limited = (
    id: string,
    over: number,
    more: Partial<Conversation> = {},
  ) =>
    chat(id, {
      ...failed,
      statusFailure: { code: 'llm.usage_limit', resetsAtMs: NOW - over },
      ...more,
    })
  const rows = goOnRows(
    [
      limited('an-hour-ago', 60 * MINUTE),
      limited('ten-minutes-ago', 10 * MINUTE),
      limited('just-now', MINUTE),
      limited('not-yet', -MINUTE),
      limited('weeks-ago', 20 * 24 * 60 * MINUTE),
      limited('child', 10 * MINUTE, { parentId: 'an-hour-ago' }),
      limited('run', 10 * MINUTE, { kind: 'automation' }),
      limited('open', 10 * MINUTE),
      limited('works', 10 * MINUTE, { status: 'working' }),
      chat('another-failure', {
        ...failed,
        statusFailure: { code: 'x', resetsAtMs: 1 },
      }),
      chat('no-time', {
        ...failed,
        statusFailure: { code: 'llm.usage_limit' },
      }),
    ],
    new Set(['open']),
    NOW,
  )
  expect(seen(rows)).toEqual(['go-on ten-minutes-ago', 'go-on an-hour-ago'])
})

it('knows somebody new from somebody who has used iii', () => {
  expect(hasUsedChats([])).toBe(false)
  expect(hasUsedChats([chat('new', { draft: true })])).toBe(false)
  expect(hasUsedChats([chat('run', { kind: 'automation' })])).toBe(false)
  expect(hasUsedChats([chat('old')])).toBe(true)
})
