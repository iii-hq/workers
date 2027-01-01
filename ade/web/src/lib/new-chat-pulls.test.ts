import { beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import {
  chatOfPull,
  forgetPulls,
  pullRows,
  readPulls,
  readRepos,
} from './new-chat-pulls'

const card = (number: number, reason: string, more: object = {}) => ({
  kind: 'pr',
  repo: 'acme/shop',
  number,
  title: `Title ${number}`,
  updated_at: '2026-12-20T10:00:00Z',
  pr: { head_sha: 'c1', checks: { failed: 1 } },
  waits: { reason, at: null },
  ...more,
})
const answer = (...items: unknown[]) => ({
  host: 'github.com',
  repos: [{ items }],
})

beforeEach(forgetPulls)

it('makes a row of what somebody has to do, and of nothing else', () => {
  const asked = '2026-12-21T10:00:00Z'
  const others = ['ready', 'draft', 'conflicts', 'assigned', 'toString']
  const rows = pullRows(
    answer(
      card(1, 'checks'),
      card(2, 'review', {
        updated_at: '2026-12-22T10:00:00Z',
        waits: { reason: 'review', at: asked },
      }),
      ...others.map((reason) => card(9, reason)),
      card(3, 'reply', { kind: 'issue' }),
      card(4, 'checks', { repo: 'evil.example/a/b' }),
      card(5, 'checks', { number: '5/../..' }),
      card(6, 'checks', { pr: { head_sha: 'c1', checks: { failed: 0 } } }),
      null,
    ),
  )
  expect(rows).toMatchObject([
    { kind: 'pull-review', title: '#2 Title 2', at: Date.parse(asked) },
    {
      kind: 'pull-checks',
      title: '#1 Title 1',
      url: 'https://github.com/acme/shop/pull/1',
      // Its last update is not when it failed.
      at: 0,
    },
  ])
})

it('makes nothing of another host, an old answer, or no answer', () => {
  const all = answer(card(1, 'checks'))
  expect(pullRows(all)).toHaveLength(1)
  for (const nothing of [
    null,
    {},
    { ...all, repos: 'x' },
    { ...all, repos: [null] },
    // The same name on a company's own server.
    { ...all, host: 'github.acme.example' },
    { ...all, late: { code: 'offline' } },
  ]) {
    expect(pullRows(nothing)).toEqual([])
  }
})

it('names a failure by its commit, and an answer by when it was written', () => {
  const key = (reason: string, more: object = {}) =>
    pullRows(answer(card(1, reason, more)))[0].key
  const failed = key('checks')
  // A comment moves the pull request, and the same failure stays the same.
  expect(key('checks', { updated_at: '2026-12-22T10:00:00Z' })).toBe(failed)
  expect(
    key('checks', { pr: { head_sha: 'c2', checks: { failed: 1 } } }),
  ).not.toBe(failed)
  const wrote = (at: string) => key('reply', { waits: { reason: 'reply', at } })
  expect(wrote('2026-12-21T10:00:00Z')).not.toBe(wrote('2026-12-21T11:00:00Z'))
})

it('asks for these repositories alone, and not again too soon', async () => {
  const call = vi.fn(async () => ({
    ...answer(card(1, 'checks')),
    refresh_ms: 600_000,
  }))
  const repos = ['acme/shop', 'me/shop']
  const read = (now: number) => readPulls({ call } as never, repos, now)
  const first = await read(0)
  expect(first).toMatchObject({ rows: [{ kind: 'pull-checks' }] })
  expect(first.hasMore).toBe(false)
  expect(await read(599_000)).toBe(first)
  expect(call.mock.calls).toEqual([
    ['github::pending', { repos }, { timeoutMs: 30_000 }],
  ])
  await read(600_000)
  expect(call).toHaveBeenCalledTimes(2)
})

it('goes on to older ones, a few pages, and says when there are more', async () => {
  let n = 0
  const sent: unknown[] = []
  const call = async (_id: string, payload: unknown) => {
    sent.push(payload)
    n += 1
    const items = answer(card(n, 'checks'), card(1, 'review'))
    return { ...items, next: `before-${n}` }
  }
  const repos = ['acme/shop']
  const read = await readPulls({ call } as never, repos, 0)
  expect(sent).toEqual([
    { repos },
    { repos, before: 'before-1' },
    { repos, before: 'before-2' },
  ])
  // The review is on every page, and here once.
  expect(read.rows.map((row) => `${row.kind} ${row.title}`)).toEqual([
    'pull-checks #1 Title 1',
    'pull-review #1 Title 1',
    'pull-checks #2 Title 2',
    'pull-checks #3 Title 3',
  ])
  expect(read.hasMore).toBe(true)
})

it('says nothing without the worker, and does not ask it over and over', async () => {
  const call = vi.fn(async () => {
    throw new Error('function_not_found')
  })
  const read = (now: number) => readPulls({ call } as never, ['acme/shop'], now)
  expect(await read(0)).toEqual({ rows: [], hasMore: false })
  await read(60_000)
  expect(call).toHaveBeenCalledTimes(1)
  // It may have come up since.
  await read(120_000)
  expect(call).toHaveBeenCalledTimes(2)
})

const mine = { repository: 'me/shop', host: 'github.com' }
it.each([
  [
    'both of a fork',
    {
      ...mine,
      remotes: [
        { name: 'origin', ...mine },
        { name: 'upstream', repository: 'Acme/Shop', host: 'github.com' },
        { name: 'friend', repository: 'ada/shop', host: 'github.com' },
      ],
    },
    ['acme/shop', 'me/shop'],
  ],
  ['its own, from a worker that lists no remotes', mine, ['me/shop']],
  ['none without a remote', { repository: null, host: null }, []],
  ['none that is elsewhere', { ...mine, host: 'gitlab.example' }, []],
  [
    'none that is elsewhere, with its remotes',
    {
      ...mine,
      host: 'gitlab.example',
      remotes: [{ name: 'origin', ...mine, host: 'gitlab.example' }],
    },
    [],
  ],
])('asks the worker for the repositories: %s', async (_, answer, repos) => {
  const call = vi.fn().mockResolvedValue(answer)
  expect(await readRepos({ call }, '/w/shop')).toEqual(repos)
  expect(call).toHaveBeenCalledExactlyOnceWith(
    'shell::scm::repository',
    { path: '/w/shop' },
    { timeoutMs: 5_000 },
  )
})

it('fails without the worker, so that it is asked again', async () => {
  const call = vi.fn().mockRejectedValue(new Error('not found'))
  await expect(readRepos({ call }, '/w/shop')).rejects.toThrow()
})

it('finds the chat a pull request is linked to', () => {
  const linked = (id: string, linked_items: unknown) =>
    ({ id, sessionMetadata: { linked_items } }) as unknown as Conversation
  const page = 'https://github.com/acme/shop/pull/1'
  const chats = [
    linked('odd', 'x'),
    linked('other', [null, { url: `${page}0` }]),
    linked('mine', [{ url: 'https://github.com/Acme/shop/pull/1' }]),
  ]
  expect(chatOfPull(page, chats)).toBe('mine')
  expect(chatOfPull(`${page}1`, chats)).toBeUndefined()
})
