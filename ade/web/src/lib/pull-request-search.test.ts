import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  __resetPullRequestCacheForTests,
  createPullRequestSearch,
  isPullRequestNumber,
  matchPullRequests,
  PULL_REQUEST_LIMIT,
  PULL_REQUEST_LIST_ID,
  PULL_REQUEST_ROWS,
  PULL_REQUEST_VIEW_ID,
  type PullRequestHit,
  pullRequestHit,
} from './pull-request-search'

function row(number: number, extra: Record<string, unknown> = {}) {
  return {
    number,
    title: `Change ${number}`,
    url: `https://github.com/o/r/pull/${number}`,
    state: 'OPEN',
    isDraft: false,
    author: { login: 'octocat' },
    ...extra,
  }
}

function pull(number: number, title = `Change ${number}`): PullRequestHit {
  return {
    number,
    title,
    url: `https://github.com/o/r/pull/${number}`,
    state: 'open',
    author: 'octocat',
  }
}

const REPOSITORY = 'shell::scm::repository'
const NOWHERE = { repository: null, host: null }

interface Remote {
  repository: string | null
  host?: string | null
}

/** The engine: the `ide` worker, which names the repository, and `github`. */
function engine(
  github: (functionId: string) => unknown,
  origin: Remote | Error = { repository: 'O/r', host: 'github.com' },
  remotes?: ({ name: string } & Remote)[],
) {
  return vi.fn(
    async (functionId: string, _payload: unknown, _options?: unknown) => {
      if (functionId !== REPOSITORY) return github(functionId)
      if (origin instanceof Error) throw origin
      return { ...origin, remotes }
    },
  )
}

describe('pullRequestHit', () => {
  it('reads number, title, state and author', () => {
    expect(pullRequestHit(row(5))).toEqual(pull(5))
    expect(pullRequestHit(row(5, { isDraft: true }))?.state).toBe('draft')
    expect(pullRequestHit(row(5, { state: 'MERGED' }))?.state).toBe('merged')
    expect(pullRequestHit(row(5, { author: null }))?.author).toBeNull()
  })

  it('refuses an address that is not this pull request on GitHub', () => {
    for (const url of [
      'https://github.com.evil.example/o/r/pull/5',
      'https://evil.example/o/r/pull/5',
      'http://github.com/o/r/pull/5',
      'https://github.com/o/r/pull/6',
      'https://github.com/o/r/issues/5',
      'https://github.com/o/r x/pull/5',
      'javascript:alert(1)',
      '',
      undefined,
    ]) {
      expect(pullRequestHit(row(5, { url })), String(url)).toBeNull()
    }
    expect(pullRequestHit(null)).toBeNull()
  })

  it('leaves out whatever follows the number', () => {
    const url = 'https://github.com/o/r/pull/5) [x](https://evil.example\n'
    expect(pullRequestHit(row(5, { url }))?.url).toBe(
      'https://github.com/o/r/pull/5',
    )
  })

  it('cuts a long title', () => {
    const title = pullRequestHit(row(5, { title: 'x'.repeat(500) }))?.title
    expect(title).toHaveLength(257)
    expect(title?.endsWith('…')).toBe(true)
  })
})

describe('matchPullRequests', () => {
  const numbers = (query: string, pulls: PullRequestHit[]) =>
    matchPullRequests(query, pulls).map((hit) => hit.number)

  it('finds a number by its start, the whole number first', () => {
    expect(numbers('12', [pull(123), pull(40), pull(12), pull(1200)])).toEqual([
      12, 123, 1200,
    ])
  })

  it('finds titles that hold every word', () => {
    const pulls = [
      pull(1, 'Fix the login page'),
      pull(2, 'Login: a new page'),
      pull(3, 'Fix the menu'),
    ]
    expect(numbers('LOGIN', pulls)).toEqual([1, 2])
    expect(numbers('fix-login', pulls)).toEqual([1])
    expect(numbers('-', pulls)).toEqual([])
    expect(numbers('', pulls)).toEqual([1, 2, 3])
  })

  it('leaves colours alone', () => {
    const pulls = [pull(1, 'Add #fff and #00ff88 and 000')]
    for (const colour of ['fff', 'FFF', '00ff88', '000', 'add']) {
      expect(numbers(colour, pulls), colour).toEqual([])
    }
    expect(isPullRequestNumber('000')).toBe(false)
    expect(isPullRequestNumber('333')).toBe(true)
  })

  it('shows a handful', () => {
    const pulls = Array.from({ length: 20 }, (_, i) => pull(100 + i))
    expect(numbers('1', pulls)).toHaveLength(PULL_REQUEST_ROWS)
    expect(numbers('change', pulls)).toHaveLength(PULL_REQUEST_ROWS)
  })
})

describe('createPullRequestSearch', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    __resetPullRequestCacheForTests()
    vi.spyOn(console, 'warn').mockImplementation(() => {})
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
  })

  it("lists the open pull requests of the folder's origin", async () => {
    const call = engine(() => ({
      value: [row(5), row(6, { url: 'https://evil.example/o/r/pull/6' })],
    }))
    expect(await createPullRequestSearch('/w', call).list()).toEqual([pull(5)])
    expect(call.mock.calls).toEqual([
      [REPOSITORY, { path: '/w' }, { timeoutMs: 5_000 }],
      [PULL_REQUEST_LIST_ID, { repo: 'o/r', limit: PULL_REQUEST_LIMIT }],
    ])
  })

  it('asks once a minute, and once per number', async () => {
    const call = engine((id) => ({
      value: id === PULL_REQUEST_LIST_ID ? [] : row(9, { state: 'MERGED' }),
    }))
    const asked = (id: string) =>
      call.mock.calls.filter(([functionId]) => functionId === id).length
    const search = createPullRequestSearch('/w', call)
    await Promise.all([search.list(), search.list()])
    await createPullRequestSearch('/w', call).list()
    expect((await search.find(9))?.state).toBe('merged')
    await search.find(9)
    expect(asked(REPOSITORY)).toBe(1)
    expect(asked(PULL_REQUEST_LIST_ID)).toBe(1)
    expect(asked(PULL_REQUEST_VIEW_ID)).toBe(1)
    vi.advanceTimersByTime(61_000)
    await search.list()
    expect(asked(PULL_REQUEST_LIST_ID)).toBe(2)
  })

  it('has nothing without a repository on GitHub', async () => {
    for (const origin of [
      NOWHERE,
      { repository: 'o/r', host: 'gitlab.com' },
      // An `ide` worker from before it named the host, or the repository.
      { repository: 'o/r' },
      new Error('function shell::scm::repository not found'),
    ]) {
      __resetPullRequestCacheForTests()
      const call = engine(() => ({ value: [row(5)] }), origin)
      const search = createPullRequestSearch('/w', call)
      expect(await search.list()).toBeNull()
      expect(await search.find(5)).toBeNull()
      const asked = call.mock.calls.map(([functionId]) => functionId)
      expect(new Set(asked)).toEqual(new Set([REPOSITORY]))
    }
  })

  // Prevents: a fork's own list, which is empty, instead of the project's.
  it.each([
    ["a fork's upstream before its origin", 'github.com', 'acme/r'],
    ['the origin when upstream is not on GitHub', 'gitlab.com', 'o/r'],
  ])('takes %s', async (_, host, repo) => {
    const call = engine(() => ({ value: [] }), undefined, [
      { name: 'friend', repository: 'friend/r', host: 'github.com' },
      { name: 'origin', repository: 'O/r', host: 'github.com' },
      { name: 'upstream', repository: 'Acme/r', host },
    ])
    await createPullRequestSearch('/w', call).list()
    expect(call).toHaveBeenLastCalledWith(
      PULL_REQUEST_LIST_ID,
      expect.objectContaining({ repo }),
    )
  })

  it('answers a failure with nothing', async () => {
    const call = engine(() => {
      throw new Error('function github::pr::list not found')
    })
    const search = createPullRequestSearch('/w', call)
    expect(await search.list()).toBeNull()
    expect(await search.find(5)).toBeNull()
  })
})
