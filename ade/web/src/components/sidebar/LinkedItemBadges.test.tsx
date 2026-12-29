// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it } from 'vitest'
import { noteChecks, resetKnownChecksForTests } from '@/lib/known-checks'
import type { LinkedItem, LinkReading } from '@/lib/linked-items'
import { conversationBadges } from './conversation-badges'
import { linkedItemBadges } from './LinkedItemBadges'
import {
  overallIssueState,
  overallState,
  previewChains,
  pullRequestChains,
  spokenTitle,
} from './linked-item-badge'
import { inStack, issue, LinkedItemBadges, pr } from './linked-item-samples'

const html = (items: LinkedItem[]) =>
  renderToStaticMarkup(<LinkedItemBadges items={items} />)

/** Each badge as its text, name, icon and address. */
function badges(items: LinkedItem[]) {
  const box = document.createElement('div')
  box.innerHTML = html(items)
  return [...box.children].map((badge) => ({
    text: badge.textContent,
    label: badge.getAttribute('aria-label'),
    icon: badge.querySelector('svg')?.getAttribute('data-iii-icon'),
    href: badge.getAttribute('href'),
    className: badge.className,
  }))
}

const keys = (items: readonly { key: string }[]) => items.map((i) => i.key)

describe('the pull request badge', () => {
  it('shows one pull request by its number and links to its page', () => {
    expect(badges([pr(482, 'open')])).toMatchObject([
      {
        text: '482',
        label: 'PR #482, open: Change 482',
        icon: 'git-pull-request',
        href: 'https://github.com/acme/shop/pull/482',
      },
    ])
  })

  it('has a symbol and a colour for each state', () => {
    const looks = (['open', 'draft', 'merged', 'closed'] as const).map(
      (state) => badges([pr(1, state)])[0],
    )
    expect(looks.map((look) => look.icon)).toEqual([
      'git-pull-request',
      'git-pull-request-draft',
      'git-merge',
      'git-pull-request-closed',
    ])
    expect(new Set(looks.map((look) => look.className)).size).toBe(4)
  })

  it('says so when the state is unknown, and names a merge request as one', () => {
    expect(badges([pr(7)])[0].label).toBe('PR #7, state unknown: Change 7')
    expect(
      badges([pr(12, 'open', { provider: 'gitlab', label: '!12' })])[0].label,
    ).toBe('MR !12, open: Change 12')
  })

  it('counts several, in the colour of their overall state', () => {
    const [badge, ...rest] = badges([pr(1, 'merged'), pr(2, 'open')])
    expect(rest).toEqual([])
    expect(badge).toMatchObject({
      text: '+2',
      label: 'PR #2, open: Change 2, and 1 more linked; overall open',
      icon: 'git-pull-request',
      href: null,
    })
  })

  it('names the top open layer of a stack beside another one', () => {
    const [badge] = badges([
      pr(9, 'merged'),
      pr(21, 'merged', inStack(1)),
      pr(22, 'open', inStack(2)),
      pr(23, 'open', inStack(3)),
    ])
    expect(badge.label).toBe(
      'PR #23, open: Change 23, and 3 more linked; overall open',
    )
  })

  it('shows a stack by its own symbol with how many of it are linked', () => {
    const stack = [pr(1, 'merged', inStack(1)), pr(2, 'merged', inStack(2))]
    expect(badges(stack)).toMatchObject([
      {
        text: '2',
        label: 'Stack of 3 pull requests, 2 linked, merged',
        icon: 'layers',
        className: expect.stringContaining('text-merged'),
      },
    ])
    expect(
      badges([pr(1, 'open', inStack(1, 2)), pr(2, 'open', inStack(2, 2))])[0]
        .label,
    ).toBe('Stack of 2 pull requests, open')
    // With another one beside it, it is no longer only a stack.
    expect(badges([...stack, pr(9, 'open')])[0]).toMatchObject({
      text: '+3',
      icon: 'git-pull-request',
    })
    // One layer alone reads as the pull request it is.
    expect(badges([pr(1, 'open', inStack(1))])[0].text).toBe('1')
  })
})

/* What the harness writes today: the address and what it names. */
describe('pull requests with no title, state or stack yet', () => {
  const bare = (number: number) => pr(number, undefined, { title: undefined })

  it('shows one by its number in the neutral colour', () => {
    const [badge] = badges([bare(7)])
    expect(badge).toMatchObject({
      text: '7',
      label: 'PR #7, state unknown',
      icon: 'git-pull-request',
      className: expect.stringContaining('text-ink-faint'),
    })
  })

  it('counts several in the neutral colour, and claims no state or stack', () => {
    expect(badges([bare(7), bare(8), bare(9)])).toMatchObject([
      {
        text: '+3',
        label: 'PR #9, state unknown, and 2 more linked',
        icon: 'git-pull-request',
        className: expect.stringContaining('text-ink-faint'),
      },
    ])
    expect(
      badges([
        pr(1, undefined, inStack(1, 2)),
        pr(2, undefined, inStack(2, 2)),
      ])[0].label,
    ).toBe('Stack of 2 pull requests')
  })
})

describe('the issue badge', () => {
  it('shows one issue by its key and links to its page', () => {
    expect(
      badges([
        issue('SHOP-1204', { state: { category: 'open', name: 'In Review' } }),
      ]),
    ).toMatchObject([
      {
        text: 'SHOP-1204',
        label: 'Issue SHOP-1204: Ticket SHOP-1204, in review',
        icon: 'circle-dot',
        href: 'https://acme.example/browse/SHOP-1204',
      },
    ])
    expect(badges([issue('7', { label: '#7' })])[0].text).toBe('7')
  })

  it('counts several, and says items when not all are issues', () => {
    expect(badges([issue('A-1'), issue('A-2')])[0]).toMatchObject({
      text: '+2',
      label: '2 linked issues',
      href: null,
    })
    expect(
      badges([issue('A-1'), issue('A-2', { kind: 'incident' })])[0].label,
    ).toBe('2 linked items')
  })

  it('stands beside the pull requests, and is no link without a page', () => {
    const both = badges([issue('A-1', { url: undefined }), pr(3, 'open')])
    expect(both.map((badge) => badge.text)).toEqual(['3', 'A-1'])
    expect(both[1].href).toBeNull()
  })

  it('draws nothing for a chat without links', () => {
    expect(html([])).toBe('')
  })
})

describe('linkedItemBadges', () => {
  it('has no badge at all for what is not linked, so a row can fold its line', () => {
    expect(linkedItemBadges([])).toEqual({})
    expect(linkedItemBadges([pr(1)]).pullRequests).toBeDefined()
    expect(linkedItemBadges([pr(1)]).issues).toBeUndefined()
    expect(linkedItemBadges([issue('A-1')]).pullRequests).toBeUndefined()
  })
})

describe('overall states', () => {
  it('is draft when all are, open while one is, merged when all are', () => {
    expect(overallState([pr(1, 'draft'), pr(2, 'draft')])).toBe('draft')
    expect(overallState([pr(1, 'draft'), pr(2, 'merged')])).toBe('open')
    expect(overallState([pr(1), pr(2, 'open')])).toBe('open')
    // Unknown is not open: nobody read that one yet.
    for (const known of ['draft', 'merged', 'closed', undefined] as const)
      expect(overallState([pr(1), pr(2, known)])).toBeUndefined()
    expect(overallState([pr(1, 'merged'), pr(2, 'merged')])).toBe('merged')
    expect(overallState([pr(1, 'merged'), pr(2, 'closed')])).toBe('closed')
  })

  it('knows the issues’ only when every one is known, or one is open', () => {
    const closed = issue('A-1', { state: { category: 'closed' } })
    const open = issue('A-2', { state: { category: 'open' } })
    expect(overallIssueState([closed, issue('A-3')])).toBeUndefined()
    expect(overallIssueState([issue('A-3'), open])).toBe('open')
    expect(overallIssueState([closed, closed])).toBe('closed')
  })

  it('tells an issue that was dropped from one that was finished', () => {
    const closed = (key: string, name?: string) =>
      issue(key, { state: { category: 'closed', name } })
    const done = closed('A-1')
    for (const name of ['Not planned', 'Duplicate']) {
      const dropped = closed('A-2', name)
      expect(badges([dropped])[0]).toMatchObject({
        icon: 'ban',
        label: `Issue A-2: Ticket A-2, ${name.toLowerCase()}`,
      })
      expect(overallIssueState([done, dropped])).toBe('dropped')
      expect(overallIssueState([dropped, done])).toBe('dropped')
    }
    expect(badges([done])[0]).toMatchObject({
      icon: 'circle-check',
      className: expect.stringContaining('text-merged'),
    })
    // A tracker's own word for finished work is not one of them.
    expect(overallIssueState([closed('A-3', 'Released')])).toBe('closed')
  })

  it('does not depend on the order of the issues', () => {
    const draft = issue('A-1', { state: { category: 'draft' } })
    const closed = issue('A-2', { state: { category: 'closed' } })
    const merged = issue('A-3', { state: { category: 'merged' } })
    expect(overallIssueState([draft, closed])).toBe('draft')
    expect(overallIssueState([closed, draft])).toBe('draft')
    expect(overallIssueState([closed, merged])).toBe('closed')
    expect(overallIssueState([merged, closed])).toBe('closed')
  })
})

describe('pullRequestChains', () => {
  it('puts open work first, then what was linked last, stacks from the bottom', () => {
    const chains = pullRequestChains([
      pr(1, 'open'),
      pr(23, 'open', inStack(3)),
      pr(21, 'merged', inStack(1)),
      pr(22, 'open', inStack(2)),
      pr(5, 'merged'),
    ])
    expect(chains.map((chain) => keys(chain.items))).toEqual([
      ['21', '22', '23'],
      ['1'],
      ['5'],
    ])
    expect(chains.map((chain) => chain.stackSize)).toEqual([3, 0, 0])
  })

  it('keeps the linked order without positions, and stacks of two repositories apart', () => {
    const chains = pullRequestChains([
      pr(1, 'open', inStack(undefined)),
      pr(2, 'open', inStack(undefined)),
      pr(3, 'open', { ...inStack(1), scope: 'acme/api' }),
    ])
    expect(chains.map((chain) => keys(chain.items))).toEqual([
      ['3'],
      ['1', '2'],
    ])
  })

  it('leaves the list it was given as it is', () => {
    const items = [pr(2, 'open', inStack(2)), pr(1, 'open', inStack(1))]
    pullRequestChains(items)
    expect(keys(items)).toEqual(['2', '1'])
  })
})

describe('a stack nobody could have made', () => {
  it('is counted all the same', () => {
    const many = Array.from({ length: 200_000 }, (_, i) =>
      pr(i, 'open', inStack(i + 1, 7)),
    )
    expect(pullRequestChains(many)[0].stackSize).toBe(200_000)
  })
})

describe('an item that says GitHub and leads elsewhere', () => {
  const elsewhere = { url: 'https://github.example.org/login' }

  it('says so in the badge’s name, alone or first of several', () => {
    expect(badges([pr(482, 'open', elsewhere)])[0].label).toBe(
      'PR #482 on github.example.org, open: Change 482',
    )
    expect(
      badges([pr(1, 'open'), pr(2, 'open', elsewhere)])[0].label,
    ).toContain('PR #2 on github.example.org, open')
    expect(
      badges([issue('7', { provider: 'github', ...elsewhere })])[0].label,
    ).toBe('Issue 7 on github.example.org: Ticket 7')
  })
})

describe('a very long title', () => {
  it('is cut in the names, between whole characters', () => {
    expect(spokenTitle('a'.repeat(200))).toBe('a'.repeat(200))
    expect(spokenTitle('a'.repeat(1_000_000))).toBe(`${'a'.repeat(200)}…`)
    // One family, eleven units long: it is there whole or not at all.
    const family = '👨‍👩‍👧‍👦'
    expect(spokenTitle('a'.repeat(195) + family.repeat(9))).toBe(
      `${'a'.repeat(195)}…`,
    )
    const title = 'word '.repeat(200)
    for (const item of [pr(1, 'open', { title }), issue('A-1', { title })])
      expect(badges([item])[0].label?.length).toBeLessThan(230)
  })
})

describe('previewChains', () => {
  it('shows eight rows and counts the rest, cutting a stack where it ends', () => {
    const chains = pullRequestChains([
      ...Array.from({ length: 5 }, (_, i) =>
        pr(i + 1, 'open', inStack(i + 1, 5)),
      ),
      ...Array.from({ length: 6 }, (_, i) => pr(i + 20, 'open')),
    ])
    const { shown, hidden } = previewChains(chains)
    expect(shown.flatMap((chain) => chain.items)).toHaveLength(8)
    expect(shown.at(-1)).toMatchObject({ stackSize: 5, linked: 5 })
    expect(shown.at(-1)?.items).toHaveLength(2)
    expect(hidden).toBe(3)
  })
})

describe('conversationBadges', () => {
  const read = (linked: unknown[]) =>
    conversationBadges({ sessionMetadata: { linked_items: linked } })

  it('reads the metadata again only when it is another', () => {
    const sessionMetadata = { linked_items: [pr(1), { id: 'broken' }] }
    const badges = conversationBadges({ sessionMetadata })
    expect(badges?.label).toBe('PR #1, state unknown: Change 1')
    expect(conversationBadges({ sessionMetadata })).toBe(badges)
    expect(read([pr(1), pr(2)])?.label).toContain('and 1 more linked')
  })

  it('says how the items stand once that was read, and only then again', () => {
    const { state: _state, ...named } = pr(1)
    const sessionMetadata = { linked_items: [named] }
    const label = (linkReadings?: LinkReading[]) =>
      conversationBadges({ sessionMetadata, linkReadings })?.label
    expect(label()).toBe('PR #1, state unknown: Change 1')
    const read: LinkReading[] = [
      { id: named.id, title: 'Fix the totals', state: { category: 'merged' } },
      { id: 'pull_request:gone', state: { category: 'open' } },
    ]
    expect(label(read)).toBe('PR #1, merged: Fix the totals')
    const checks = { total: 3, passed: 1, failed: 0, running: 2 }
    const open: LinkReading[] = [
      { id: named.id, state: { category: 'open' }, checks },
    ]
    const box = document.createElement('div')
    box.innerHTML = renderToStaticMarkup(
      conversationBadges({ sessionMetadata, linkReadings: open })?.pullRequests,
    )
    expect(box.textContent).toBe('12/3')
    const badges = conversationBadges({ sessionMetadata, linkReadings: read })
    expect(conversationBadges({ sessionMetadata, linkReadings: read })).toBe(
      badges,
    )
    // Unlinked while it was read: the metadata says what is linked.
    expect(
      conversationBadges({
        sessionMetadata: { linked_items: [] },
        linkReadings: read,
      }),
    ).toBeUndefined()
  })

  it('has none without links, from an engine or a worker that knows none', () => {
    expect(conversationBadges({})).toBeUndefined()
    expect(conversationBadges({ sessionMetadata: {} })).toBeUndefined()
    expect(read([])).toBeUndefined()
    expect(read([{ id: 'broken' }])).toBeUndefined()
  })

  it('counts an item named twice once', () => {
    expect(read([pr(1), pr(1)])?.label).toBe('PR #1, state unknown: Change 1')
  })

  describe('with checks', () => {
    afterEach(resetKnownChecksForTests)
    const running = { total: 22, passed: 13, failed: 0, running: 9 }
    const gitlab = {
      id: 'pull_request:gitlab.com/acme/shop#12',
      provider: 'gitlab',
      host: 'gitlab.com',
      label: '!12',
      checks: running,
    }

    it('has them behind it, whatever service it is on', () => {
      expect(badges([pr(12, 'open', gitlab)])).toMatchObject([
        {
          text: '129/22',
          label: 'MR !12, open: Change 12, checks, last known: 9 of 22 running',
        },
      ])
      expect(badges([pr(12, 'merged', gitlab)])[0].text).toBe('12')
      const one = badges([pr(1, 'merged'), pr(12, 'open', gitlab)])[0]
      expect(one.label).toMatch(/9 of 22 running, of the one still open$/)
    })

    it('is grey for what ran once, and red as soon as one failed', () => {
      const dot = (items: LinkedItem[]) => {
        const box = document.createElement('div')
        box.innerHTML = html(items)
        return box.querySelector('.rounded-full')?.className ?? ''
      }
      const old = dot([pr(12, 'open', gitlab)])
      expect(old).not.toContain('pulse')
      const failed = { total: 5, passed: 4, failed: 1, running: 0 }
      noteChecks({ repo: 'acme/shop', number: 1 }, failed)
      const both = [pr(1, 'open'), pr(12, 'open', gitlab)]
      expect(dot(both)).toBe(dot([pr(1, 'open')]))
      expect(dot(both)).not.toBe(old)
      expect(badges(both)[0]).toMatchObject({
        text: '+21/27',
        label: expect.stringMatching(
          /checks, partly last known: 1 failing · 9 running, in all 2 open pull requests$/,
        ),
      })
    })

    it('says in the list that they are the last known', () => {
      const list = linkedItemBadges([pr(12, 'open', gitlab)]).pullRequestList
      const box = document.createElement('div')
      box.innerHTML = renderToStaticMarkup(list)
      expect(box.textContent).toContain('9/22last known')
      expect(box.querySelector('.sr-only')?.textContent).toBe(
        'checks, last known: 9 of 22 running',
      )
    })

    it('has the dot alone beside an issue, whose key needs the room', () => {
      expect(badges([issue('SHOP-7', { checks: running })])[0]).toMatchObject({
        text: 'SHOP-7',
        label: expect.stringContaining('9 of 22 running'),
      })
    })
  })

  it('has a list for the hover card only with a pull request in it', () => {
    expect(read([issue('SHOP-7')])?.pullRequestList).toBeUndefined()
    const box = document.createElement('div')
    box.innerHTML = renderToStaticMarkup(
      read([pr(1, 'open', inStack(1)), pr(2, 'open', inStack(2)), issue('A')])
        ?.pullRequestList,
    )
    expect(box.textContent).toBe(
      'Stack2 of 3 pull requests#1Change 1#2Change 2',
    )
    // The pointer never gets to that card, so nothing in it is a link.
    expect(box.querySelector('a')).toBeNull()
  })
})
