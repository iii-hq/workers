import { describe, expect, it } from 'vitest'
import {
  foreignHost,
  githubPullRequest,
  githubPullRequestId,
  isPageOf,
  linkErrorText,
  linkedExtra,
  linkedItems,
  linkHolder,
  readLinkInput,
  unlinkedFrom,
  withReadings,
} from './linked-items'

const pr = {
  id: 'pull_request:github.com/acme/shop#482',
  kind: 'pull_request',
  provider: 'github',
  host: 'github.com',
  scope: 'Acme/Shop',
  key: '482',
  label: '#482',
  url: 'https://github.com/Acme/Shop/pull/482',
  source: 'manual',
  linked_at_ms: 1,
}
const read = (...items: unknown[]) =>
  linkedItems({ sessionMetadata: { linked_items: items } })

describe('linkedItems', () => {
  it('reads what the harness stored and skips what it cannot', () => {
    const ticket = {
      id: 'issue:kanban#kan-5',
      kind: 'issue',
      provider: 'kanban',
      key: 'KAN-5',
      state: { category: 'open', name: 'In review' },
    }
    const items = read(pr, null, { id: 'x' }, ticket)
    expect(items.map((item) => item.label)).toEqual(['#482', 'KAN-5'])
    expect(items[1].state).toEqual({ category: 'open', name: 'In review' })
    expect(linkedItems({ sessionMetadata: { linked_items: 'x' } })).toEqual([])
    expect(linkedItems(null)).toEqual([])
  })

  it('puts what was read over the items, and links nothing by it', () => {
    const state = { category: 'open', name: 'In review' }
    const stack = { id: 'acme/shop:till', size: 3, position: 2 }
    const old = { ...pr, id: 'old', title: 'Old', state, stack }
    const named = read(pr, { ...pr, id: 'mine', title: 'Mine' }, old)
    expect(withReadings(named, [])).toBe(named)
    const [first, mine, last, ...more] = withReadings(
      named,
      read(
        { ...pr, title: 'Fix the till', state, stack },
        { ...pr, id: 'mine', state },
        { ...pr, id: 'unlinked', state },
      ),
    )
    expect(first).toEqual({ ...named[0], title: 'Fix the till', state, stack })
    // Nobody read a title there: the one given by hand stays.
    expect(mine).toEqual({ ...named[1], state })
    // Nothing was read of it: it stays as it is.
    expect(last).toEqual(named[2])
    expect(more).toEqual([])
  })

  it('gives an item once, however often the metadata has it', () => {
    const again = { ...pr, title: 'Another title' }
    const items = read(pr, { ...pr, id: 'x' }, again)
    expect(items.map(({ id }) => id)).toEqual([pr.id, 'x'])
    expect(items[0].title).toBeUndefined()
  })

  it('reads the stack of a pull request, and none that makes no sense', () => {
    const stack = { id: 'acme/shop:till', size: 3, position: 2 }
    expect(read({ ...pr, stack })[0].stack).toEqual(stack)
    for (const broken of [null, 'x', { size: 3 }, { id: 'a', size: 0 }]) {
      expect(read({ ...pr, stack: broken })[0].stack).toBeUndefined()
    }
  })

  it('never opens anything but a web page', () => {
    expect(read({ ...pr, url: 'javascript:alert(1)' })[0].url).toBeUndefined()
  })
})

describe('github pull requests', () => {
  it('are the ones gh can read, under the id the harness gives them', () => {
    const [item] = read(pr)
    const ref = githubPullRequest(item)
    expect(ref).toMatchObject({ repo: 'acme/shop', number: 482 })
    expect(ref && githubPullRequestId(ref)).toBe(item.id)
    for (const other of [
      { ...pr, url: 'https://gitlab.com/acme/shop/-/merge_requests/482' },
      { ...pr, url: 'https://github.com/acme/other/pull/482' },
      // Linked by its kind and key: the address is not known to be the item.
      { ...pr, id: 'pull_request:github@github.com/acme/shop#482' },
      { ...pr, url: undefined },
    ]) {
      expect(githubPullRequest(read(other)[0])).toBeNull()
    }
  })
})

it('knows the pages of an item, and not those of its neighbours', () => {
  const [item] = read(pr)
  for (const page of ['', '/files', '#issue-1', '?w=1']) {
    expect(isPageOf(item, `https://github.com/acme/shop/pull/482${page}`)).toBe(
      true,
    )
  }
  expect(isPageOf(item, 'https://github.com/acme/shop/pull/4821')).toBe(false)
  expect(isPageOf({ ...item, url: undefined }, 'https://x.example')).toBe(false)
  const repo = {
    ...item,
    kind: 'repository',
    url: 'https://github.com/acme/shop',
  }
  expect(isPageOf(repo, 'https://github.com/acme/shop')).toBe(true)
  expect(isPageOf(repo, 'https://github.com/acme/shop/issues/7')).toBe(false)
})

describe('readLinkInput', () => {
  it('takes an address, or a number of the folder’s repository', () => {
    const url = 'https://gitlab.com/acme/shop/-/issues/2'
    expect(readLinkInput(` ${url} `, null)).toEqual({ url })
    for (const typed of ['482', '#482', 'gh pr checkout 482', 'gh co #482']) {
      expect(readLinkInput(typed, 'acme/shop')).toEqual({
        url: 'https://github.com/acme/shop/pull/482',
      })
      expect(readLinkInput(typed, null)).toHaveProperty('error')
    }
  })

  it('says what to type instead, once something is typed', () => {
    for (const typed of [
      '#0',
      'the till',
      'javascript:alert(1)',
      '9'.repeat(20),
    ]) {
      expect(readLinkInput(typed, 'acme/shop')).toHaveProperty('error')
      expect(readLinkInput(typed, null)).toHaveProperty('error')
    }
    expect(readLinkInput('  ', 'acme/shop')).toBeNull()
  })
})

it('counts what is linked beside what was gathered, each once', () => {
  const issue = {
    ...pr,
    id: 'issue:gitlab.com/acme/shop#7',
    kind: 'issue',
    url: 'https://gitlab.com/acme/shop/-/issues/7',
  }
  const items = read(pr, issue)
  const gathered = {
    pullRequests: [{ repo: 'acme/shop', number: 482 }],
    links: [{ url: `${issue.url}#note_1` }, { url: 'https://example.com' }],
  }
  expect(linkedExtra(items, { pullRequests: [], links: [] })).toBe(2)
  expect(linkedExtra(items, gathered)).toBe(0)
  expect(linkedExtra([], gathered)).toBe(0)
})

it('an error reads without its code, in the shape the engine sends', () => {
  const message = 'handler error: harness/invalid_request: Say which'
  expect(linkErrorText({ code: 'invocation_failed', message })).toBe(
    'Say which',
  )
  expect(linkErrorText(new Error('offline'))).toBe('offline')
  expect(linkErrorText('offline')).toBe('offline')
  for (const nothing of [null, {}, { message: 3 }]) {
    expect(linkErrorText(nothing)).toBe('The engine did not say why.')
  }
})

it('a sub-agent, also of a side chat, shows what its root is linked to', () => {
  type Chat = Parameters<typeof linkHolder>[0]
  const root: Chat = { id: 'root' }
  const child: Chat = { id: 'child', parentId: 'root' }
  const side: Chat = { id: 'side', sessionMetadata: { side_chat_of: 'child' } }
  const helper: Chat = { id: 'helper', parentId: 'side' }
  const all = [helper, side, child, root]
  expect(linkHolder(helper, all)).toBe(root)
  expect(linkHolder(root, all)).toBe(root)
  // Above what this tab knows, and in a circle, it stops.
  expect(linkHolder(helper, [helper, side])).toBe(side)
  const loop: Chat = { id: 'a', parentId: 'a' }
  expect(linkHolder(loop, [loop])).toBe(loop)
})

it('takes an unlinked pull request off its chat and the one that held it', () => {
  const root = { id: 'root' }
  const child = { id: 'child', parentId: 'root' }
  expect(unlinkedFrom(child, [root, child])).toEqual([child, root])
  expect(unlinkedFrom(root, [root, child])).toEqual([root])
})

it('knows a ticket by the address of its board or its list', () => {
  const site = 'https://acme.atlassian.net'
  const [ticket] = linkedItems({
    sessionMetadata: {
      linked_items: [
        {
          id: 'issue:acme.atlassian.net/SHOP-7',
          kind: 'issue',
          provider: 'jira',
          key: 'SHOP-7',
          url: `${site}/browse/SHOP-7`,
        },
      ],
    },
  })
  for (const page of [
    '/jira/software/projects/SHOP/boards/1?selectedIssue=SHOP-7',
    '/jira/software/c/projects/SHOP/issues/SHOP-7',
  ])
    expect(isPageOf(ticket, site + page), page).toBe(true)
  expect(isPageOf(ticket, `${site}/jira/boards/1?selectedIssue=SHOP-71`)).toBe(
    false,
  )
})

describe('foreignHost', () => {
  it('names the host an item that says GitHub really leads to', () => {
    const host = (url?: string, provider = 'github') =>
      foreignHost({ provider, url })
    expect(host('https://github.com/acme/shop/pull/1')).toBeUndefined()
    expect(host('https://GitHub.com/acme/shop/pull/1')).toBeUndefined()
    expect(host('https://github.com@evil.example/1')).toBe('evil.example')
    expect(host('https://github.com.evil.example/1')).toBe(
      'github.com.evil.example',
    )
    expect(host('https://github.com:8443/1')).toBe('github.com:8443')
    expect(host('https://[')).toBeUndefined()
    expect(host()).toBeUndefined()
  })

  it('names the server of any service, and not where a worker keeps its own', () => {
    const host = (provider: string, url: string) =>
      foreignHost({ provider, url })
    expect(host('gitlab', 'https://git.example.org/1')).toBe('git.example.org')
    expect(host('gitlab', 'https://gitlab.com/1')).toBeUndefined()
    expect(host('jira', 'https://acme.atlassian.net/1')).toBeUndefined()
    expect(host('jira', 'https://jira.example.org/1')).toBe('jira.example.org')
    expect(host('forgejo', 'https://codeberg.org/1')).toBe('codeberg.org')
    expect(host('kanban', 'https://board.example.org/1')).toBeUndefined()
    expect(host('constructor', 'https://x.example.org/1')).toBeUndefined()
  })
})
