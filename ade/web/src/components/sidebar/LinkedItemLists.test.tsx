// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { LinkedItem } from '@/lib/linked-items'
import { linkedItemBadges } from './LinkedItemBadges'
import { inStack, issue, LinkedItemBadges, pr } from './linked-item-samples'
import { SidebarThreadRow } from './thread-row/SidebarThreadRow'
import { base } from './thread-row/thread-row-samples'

describe('the hover list', () => {
  let host: HTMLDivElement
  let root: Root
  const onRow = vi.fn()

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.useFakeTimers()
    onRow.mockClear()
    onRowDrag.mockClear()
    host = document.createElement('div')
    document.body.append(host)
    root = createRoot(host)
  })
  afterEach(() => {
    act(() => root.unmount())
    host.remove()
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  const onRowDrag = vi.fn()

  /** The badge, on a row like the chat's, inside the app's own provider. */
  function render(items: LinkedItem[]) {
    act(() =>
      root.render(
        <TooltipProvider>
          {/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: stands in for the chat's row. */}
          <div
            draggable
            onClick={onRow}
            onDoubleClick={onRow}
            onDragStart={onRowDrag}
          >
            <LinkedItemBadges items={items} />
          </div>
        </TooltipProvider>,
      ),
    )
    const badge = host.querySelector<HTMLElement>('[data-slot$="-trigger"]')
    if (!badge) throw new Error('no badge')
    return badge
  }

  const openList = () =>
    document.querySelector(
      '[data-slot="tooltip-content"], [data-slot="popover-content"]',
    )

  const wait = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms)
    })

  async function rest(badge: HTMLElement, ms: number) {
    act(() => {
      badge.dispatchEvent(new MouseEvent('mouseenter'))
      badge.dispatchEvent(new MouseEvent('mousemove', { bubbles: true }))
    })
    await wait(ms)
  }

  async function hover(items: LinkedItem[]) {
    await rest(render(items), 700)
    const list = openList()
    if (!list) throw new Error('the list did not open')
    return list
  }

  const rows = (list: Element) =>
    [...list.querySelectorAll('[data-linked-item]')].map((row) => ({
      text: row.textContent,
      href: row.querySelector('a')?.getAttribute('href'),
    }))

  it('names each pull request, linked to its page, under its stack', async () => {
    const list = await hover([
      pr(1, 'merged', inStack(1)),
      pr(2, 'open', inStack(2)),
      pr(9, 'open'),
    ])
    expect(rows(list)).toEqual([
      { text: '#9Change 9', href: 'https://github.com/acme/shop/pull/9' },
      { text: '#1Change 1', href: 'https://github.com/acme/shop/pull/1' },
      { text: '#2Change 2', href: 'https://github.com/acme/shop/pull/2' },
    ])
    const stack = list.querySelector('[data-linked-stack]')
    expect(stack?.textContent).toContain('Stack2 of 3 pull requests')
    expect(stack?.querySelectorAll('[data-linked-item]')).toHaveLength(2)
    expect(stack?.querySelector('[aria-label="Merged"]')).not.toBeNull()
  })

  it('counts the whole stack also where the list is cut', async () => {
    const list = await hover([
      ...Array.from({ length: 5 }, (_, i) =>
        pr(i + 1, 'open', inStack(i + 1, 5)),
      ),
      ...Array.from({ length: 6 }, (_, i) => pr(i + 20, 'open')),
    ])
    const stack = list.querySelector('[data-linked-stack]')
    expect(stack?.querySelectorAll('[data-linked-item]')).toHaveLength(2)
    expect(stack?.textContent).toContain('Stack5 pull requests')
  })

  it('says where an item is as the Context panel does, with a logo iii has', async () => {
    const list = await hover([
      issue('7', {
        provider: 'github',
        scope: 'acme/shop',
        url: 'https://github.com/acme/shop/issues/7',
      }),
      issue('SHOP-7'),
      issue('SHOP-8', { title: undefined }),
      issue('T-1', { provider: '', scope: '' }),
    ])
    const [onGithub, onJira, untitled, nowhere] =
      list.querySelectorAll('[data-linked-item]')
    expect(onGithub.textContent).toBe('7Ticket 7GitHub · acme/shop')
    expect(onJira.textContent).toBe('SHOP-7Ticket SHOP-7Jira · SHOP')
    // The scope stands in for a title nobody read yet: it is said once.
    expect(untitled.textContent).toBe('SHOP-8SHOPJira')
    expect(nowhere.textContent).toBe('T-1Ticket T-1')
    expect(onGithub.querySelector('[data-logo="github"]')).not.toBeNull()
    expect(onJira.querySelector('[data-logo]')).toBeNull()
  })

  it('names the real host of an item that only says GitHub, without the logo', async () => {
    const url = 'https://github.example.org/login'
    const [pull] = (
      await hover([pr(1, 'open', { url }), pr(2, 'open')])
    ).querySelectorAll('[data-linked-item*="#1"]')
    expect(pull.textContent).toBe('#1Change 1github.example.org · acme/shop')
    expect(pull.querySelector('[data-logo]')).toBeNull()
  })

  it('reads a title in the direction of most of its words', async () => {
    const title = 'Webhook إعادة المحاولة عند الفشل'
    const list = await hover([pr(1, 'open', { title }), pr(2, 'open')])
    const dirs = [...list.querySelectorAll('[data-linked-item] [dir]')]
    expect(dirs.map((el) => el.getAttribute('dir'))).toEqual(['ltr', 'rtl'])
  })

  it('names the service of a pull request that is not on GitHub', async () => {
    const list = await hover([
      pr(12, 'open', { provider: 'gitlab', label: '!12' }),
      pr(3, 'open'),
    ])
    expect(rows(list).map((row) => row.text)).toEqual([
      '#3Change 3',
      '!12Change 12GitLab · acme/shop',
    ])
  })

  it.each([
    ['one', [pr(1, 'open')]],
    ['several', [pr(1, 'open'), pr(2, 'open')]],
  ])(
    'opens after a rest of 600 ms, not on the way past (%s)',
    async (_, items) => {
      const badge = render(items)
      await rest(badge, 500)
      expect(openList()).toBeNull()
      await wait(200)
      expect(openList()).not.toBeNull()
    },
  )

  it('cuts both lists at eight and says how many are left', async () => {
    for (const items of [
      Array.from({ length: 53 }, (_, i) => pr(i + 1, 'open')),
      Array.from({ length: 53 }, (_, i) => issue(`A-${i + 1}`)),
    ]) {
      const list = await hover(items)
      expect(rows(list)).toHaveLength(8)
      expect(
        list.querySelector('[data-linked-items-hidden]')?.textContent,
      ).toBe('+45 more')
      act(() => root.render(null))
    }
  })

  it('expands a popup in place and focuses the first new item, even inside a stack', async () => {
    for (const items of [
      Array.from({ length: 10 }, (_, i) =>
        pr(i + 1, 'open', inStack(i + 1, 10)),
      ),
      Array.from({ length: 10 }, (_, i) => issue(`A-${i + 1}`)),
    ]) {
      const badge = render(items)
      act(() => badge.click())
      await wait(50)
      const list = openList()
      if (!list) throw new Error('the list did not open')
      expect(rows(list)).toHaveLength(8)
      const more = list.querySelector<HTMLButtonElement>(
        'button[data-linked-items-hidden]',
      )
      expect(more?.textContent).toBe('+2 more')
      expect(more?.classList.contains('h-control-touch')).toBe(true)
      act(() => more?.click())
      await wait(50)
      expect(openList()).toBe(list)
      expect(rows(list)).toHaveLength(10)
      expect(list.querySelector('[data-linked-items-hidden]')).toBeNull()
      expect(document.activeElement).toBe(list.querySelectorAll('a')[8])
      expect(onRow).not.toHaveBeenCalled()
      act(() => root.render(null))
    }
  })

  it('keeps the overflow count in the row’s hover card as text', () => {
    const items = Array.from({ length: 10 }, (_, i) => pr(i + 1, 'open'))
    act(() => root.render(linkedItemBadges(items).pullRequestList))
    expect(rows(host)).toHaveLength(8)
    expect(host.querySelector('[data-linked-items-hidden]')?.textContent).toBe(
      '+2 more',
    )
    expect(host.querySelector('a, button')).toBeNull()
  })

  it('does not open the chat from a link, on the badge or in the list', async () => {
    const list = await hover([pr(1, 'open'), pr(2, 'open')])
    const link = list.querySelector('a')
    link?.addEventListener('click', (event) => event.preventDefault())
    act(() => link?.click())
    act(() => {
      link?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    })
    expect(onRow).not.toHaveBeenCalled()

    const badge = render([pr(1, 'open')])
    badge.addEventListener('click', (event) => event.preventDefault())
    act(() => badge.click())
    expect(onRow).not.toHaveBeenCalled()
  })

  it.each([
    ['several', [pr(1, 'open'), pr(2, 'open')]],
    ['a stack', [pr(1, 'open', inStack(1)), pr(2, 'open', inStack(2))]],
    ['one without a page', [issue('A-1', { url: undefined })]],
  ])(
    'opens the list at once on a click, not the chat (%s)',
    async (_, items) => {
      const badge = render(items)
      act(() => badge.focus())
      // What Enter and a tap end in, too: a click on a real button.
      expect(badge.tagName).toBe('BUTTON')
      act(() => badge.click())
      // The focus moves in with the next frame.
      await wait(50)
      const list = openList()
      expect(list?.getAttribute('role')).toBe('dialog')
      expect(list?.getAttribute('aria-label')).toBe(
        badge.getAttribute('aria-label'),
      )
      expect(list?.contains(document.activeElement)).toBe(true)
      expect(onRow).not.toHaveBeenCalled()

      act(() => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
        )
      })
      await wait(300)
      expect(openList()).toBeNull()
      expect(document.activeElement).toBe(badge)
    },
  )

  it('is no part of the row: not its edge, and not for the row’s own card', async () => {
    act(() =>
      root.render(
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger
              delay={600}
              // biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: stands in for the chat's row.
              render={<div onClick={onRow} />}
            >
              <LinkedItemBadges items={[pr(1, 'open'), pr(2, 'open')]} />
            </TooltipTrigger>
            <TooltipContent>The chat’s card</TooltipContent>
          </Tooltip>
        </TooltipProvider>,
      ),
    )
    act(() => host.querySelector<HTMLElement>('button')?.click())
    await wait(50)
    const list = document.querySelector<HTMLElement>(
      '[data-slot="popover-content"]',
    )
    // The popup itself: its padding, beside every row of the list.
    act(() => list?.click())
    expect(onRow).not.toHaveBeenCalled()
    act(() => {
      for (const type of ['pointerover', 'mouseover', 'mousemove'])
        list?.dispatchEvent(new MouseEvent(type, { bubbles: true }))
    })
    await wait(700)
    expect(list?.isConnected).toBe(true)
    expect(document.body.textContent).not.toContain('The chat’s card')
  })

  it('does not drag the chat with a link of the list', async () => {
    const list = await hover([pr(1, 'open'), pr(2, 'open')])
    act(() => {
      list
        .querySelector('a')
        ?.dispatchEvent(new Event('dragstart', { bubbles: true }))
    })
    expect(onRowDrag).not.toHaveBeenCalled()
    // The badge itself is part of the row: a drag from it moves the chat.
    const badge = render([pr(1, 'open')])
    expect(badge.getAttribute('draggable')).toBe('false')
  })

  it('leaves the app its shortcuts, on the badge and in the list', async () => {
    const heard = vi.fn()
    window.addEventListener('keydown', heard)
    const key = () => new KeyboardEvent('keydown', { key: 'k', bubbles: true })
    const list = await hover([pr(1, 'open'), pr(2, 'open')])
    act(() => {
      list.querySelector('a')?.dispatchEvent(key())
    })
    expect(heard).toHaveBeenCalledTimes(1)
    const badge = render([pr(1, 'open')])
    act(() => {
      badge.dispatchEvent(key())
    })
    expect(heard).toHaveBeenCalledTimes(2)
    window.removeEventListener('keydown', heard)
  })
})

describe('the row’s card and a badge’s list', () => {
  let host: HTMLDivElement
  let root: Root
  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.useFakeTimers()
    host = document.body.appendChild(document.createElement('div'))
    root = createRoot(host)
  })
  afterEach(() => {
    act(() => root.unmount())
    host.remove()
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  const wait = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
  /** What a pointer sends as it comes to `target`. */
  const moveTo = (target: Element) =>
    act(async () => {
      for (const type of ['mouseenter', 'mouseover', 'mousemove'])
        target.dispatchEvent(
          new MouseEvent(type, { bubbles: type !== 'mouseenter' }),
        )
    })
  const open = () => ({
    card: document.querySelector('[data-thread-hover-card]') !== null,
    list: document.querySelector('[data-linked-item] a') !== null,
  })

  function draw(count: number) {
    const items = Array.from({ length: count }, (_, i) => pr(i + 1, 'open'))
    const { pullRequests } = linkedItemBadges(items)
    act(() =>
      root.render(
        <TooltipProvider>
          <SidebarThreadRow {...base} pullRequestBadge={pullRequests} />
        </TooltipProvider>,
      ),
    )
    return {
      row: host.querySelector('[data-row-variant]') as HTMLElement,
      badge: host.querySelector('[data-linked-badge]') as HTMLElement,
    }
  }

  // Relies on `data-base-ui-tooltip-trigger`, which Base UI may rename.
  it.each([1, 2])(
    'are never open together under a pointer (%i linked)',
    async (count) => {
      const { row, badge } = draw(count)
      await moveTo(row)
      await wait(700)
      expect(open()).toEqual({ card: true, list: false })
      await moveTo(badge)
      expect(open().card).toBe(false)
      await wait(700)
      expect(open()).toEqual({ card: false, list: true })
    },
  )

  it.each([1, 2])(
    'nor does the card come first on the way to a badge (%i linked)',
    async (count) => {
      const { row, badge } = draw(count)
      await moveTo(row)
      await wait(300)
      await moveTo(badge)
      await wait(400)
      expect(open().card).toBe(false)
      await wait(300)
      expect(open()).toEqual({ card: false, list: true })
    },
  )

  it.each([1, 2])(
    'nor when the keyboard opened the card (%i linked)',
    async (count) => {
      const { row, badge } = draw(count)
      await act(async () => row.focus())
      await wait(700)
      expect(open().card).toBe(true)
      await moveTo(badge)
      await wait(700)
      expect(open()).toEqual({ card: false, list: true })
    },
  )
})
