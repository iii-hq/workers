// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it } from 'vitest'
import { noteChecks, resetKnownChecksForTests } from '@/lib/known-checks'
import type { LinkedItem } from '@/lib/linked-items'
import { markdownTree } from '@/lib/markdown'
import { LinkedItemsContext } from './linked-item-look'

const PULL = 'https://github.com/acme/shop/pull/482'

const item = (over: Partial<LinkedItem>): LinkedItem => ({
  id: 'pull_request:github.com/acme/shop#482',
  kind: 'pull_request',
  provider: 'github',
  host: 'github.com',
  scope: 'acme/shop',
  key: '482',
  label: '#482',
  url: PULL,
  title: 'Fix the till',
  state: { category: 'open' },
  ...over,
})

/** The links of `source`, in a chat with these items. */
function links(source: string, items: LinkedItem[] = []) {
  const container = document.createElement('div')
  container.innerHTML = renderToStaticMarkup(
    <LinkedItemsContext.Provider value={items}>
      {markdownTree(source, false)}
    </LinkedItemsContext.Provider>,
  )
  return Array.from(container.querySelectorAll('a')).map((link) => {
    const marks = link.querySelectorAll('.chat-link-mark')
    return {
      marks: marks.length,
      color: /text-glyph-\w+/.exec(marks[0]?.className ?? '')?.[0],
      title: link.getAttribute('title'),
      text: link.textContent,
      hidden: marks[0]?.getAttribute('aria-hidden'),
      checks: link.querySelector('.chat-link-checks')?.textContent,
    }
  })
}

afterEach(resetKnownChecksForTests)

describe('a link in a message', () => {
  it('has the symbol, and the colour and words of an item of the chat', () => {
    expect(links(`See [the fix](${PULL}/files).`, [item({})])).toEqual([
      {
        marks: 1,
        color: 'text-glyph-green',
        title: 'Fix the till, Open',
        // Nothing is added to what is copied or read out.
        text: 'the fix',
        hidden: 'true',
      },
    ])
  })

  it('says its own title first', () => {
    const [link] = links(`[the fix](${PULL} "Read this")`, [item({})])
    expect(link.title).toBe('Read this, Fix the till, Open')
  })

  it.each([
    ['merged', 'text-glyph-purple'],
    ['closed', 'text-glyph-rose'],
  ] as const)('is coloured when it is %s', (category, color) => {
    const [link] = links(PULL, [item({ state: { category } })])
    expect(link.color).toBe(color)
  })

  it('has the symbol alone when the chat is not linked to it', () => {
    const found = links(
      `${PULL}1 and \`https://github.com/acme/shop/issues/7\``,
      [item({})],
    )
    expect(found.map(({ marks, color }) => [marks, color])).toEqual([
      [1, undefined],
      [1, undefined],
    ])
    expect(found[0].title).toBeNull()
  })

  it('knows a ticket by each of its addresses', () => {
    const ticket = item({
      kind: 'issue',
      provider: 'jira',
      url: 'https://acme.atlassian.net/browse/SHOP-7',
      title: 'Count the change',
      state: { category: 'open', name: 'In review' },
    })
    for (const address of [
      'https://acme.atlassian.net/browse/SHOP-7?focusedCommentId=1',
      'https://acme.atlassian.net/jira/software/c/projects/SHOP/issues/SHOP-7',
      'https://acme.atlassian.net/jira/software/projects/SHOP/boards/1?selectedIssue=shop-7',
    ]) {
      const [link] = links(address, [ticket])
      expect(link.title).toBe('Count the change, In review')
    }
  })

  it('knows an item whose address alone says nothing', () => {
    const url = 'https://git.example.com/acme/shop/issues/7'
    expect(links(url)[0].marks).toBe(0)
    const own = item({ kind: 'issue', provider: 'gitea', url })
    expect(links(url, [own])[0]).toMatchObject({
      marks: 1,
      color: 'text-glyph-green',
    })
  })

  it('is one link when its text is the address as code', () => {
    const found = links(`[\`${PULL}\`](${PULL})`)
    expect(found.map(({ marks }) => marks)).toEqual([1])
  })

  it('has none for another address, nor around a picture', () => {
    const found = links(
      `https://example.com [![CI](https://example.com/ci.svg)](${PULL})`,
    )
    expect(found.map(({ marks }) => marks)).toEqual([0, 0])
  })

  describe('and the checks of a pull request', () => {
    const counts = { total: 22, passed: 13, failed: 0, running: 9 }
    const note = () => noteChecks({ repo: 'acme/shop', number: 482 }, counts)

    it('shows them behind the text and says them, once they were read', () => {
      expect(links(PULL, [item({})])[0].checks).toBeUndefined()
      note()
      for (const source of [`${PULL}/files`, `\`${PULL}\``]) {
        expect(links(source, [item({})])[0]).toMatchObject({
          checks: '9/22',
          title: 'Fix the till, Open, checks: 9 of 22 running',
        })
      }
    })

    it('shows what another service said, and that it is the last known', () => {
      const id = 'pull_request:gitlab.com/acme/shop#482'
      const other = item({ id, provider: 'gitlab', checks: counts })
      expect(links(PULL, [other])[0]).toMatchObject({
        checks: '9/22',
        title: 'Fix the till, Open, checks, last known: 9 of 22 running',
      })
    })

    it.each<[string, LinkedItem[]]>([
      ['is not linked to the chat', []],
      ['is merged', [item({ state: { category: 'merged' } })]],
      ['is only called one on GitHub', [item({ id: 'pull_request:x#482' })]],
    ])('shows none when it %s', (_, items) => {
      note()
      expect(links(PULL, items)[0].checks).toBeUndefined()
    })
  })
})
