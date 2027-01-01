// @vitest-environment jsdom
import { Code, Globe } from '@iii-workers/icons'
import { act, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { createLentStore } from '@/lib/lent-tabs'
import { registerExtPage } from '@/lib/ui-slots'
import { ExtPage } from '@/pages/Ext'
import type { LentTab, LentTabs, PageRenderProps } from '@/types/injectable-ui'
import { PaneRow } from './PaneRow'

vi.mock('@/components/workspace/PaneSplitMenu', () => ({
  PaneSplitMenu: () => <button type="button" aria-label="Split pane" />,
}))

const PAGES = [
  { id: 'ide', screen: 'ext:ide' },
  { id: 'web', screen: 'ext:browser' },
]
const OPTIONS = [
  { value: 'ext:ide', label: 'IDE', icon: Code },
  { value: 'ext:browser', label: 'Browser', icon: Globe },
]

/** A page with web pages of its own, as the browser's is. */
let page: {
  tabs: LentTab[] | null
  active: string | null
  /** What the person answers when the page asks before it closes a tab. */
  mayClose: boolean
  moved: unknown[]
  /** What a page gives only when it needs it. */
  more: Partial<LentTabs>
}
let redraw: () => void
let drawn = 0
function Web({ lendTabs }: PageRenderProps) {
  const [, again] = useState(0)
  redraw = () => again((n) => n + 1)
  drawn += 1
  // At every draw, as a careless page would: the row must not draw it again.
  useEffect(() => {
    lendTabs?.({
      tabs: page.tabs,
      activeId: page.active,
      onSelect: (id) => {
        page.active = id
        redraw()
      },
      onClose: async (id) => {
        if (!page.mayClose) return false
        page.tabs = page.tabs?.filter((tab) => tab.id !== id) ?? null
        redraw()
        return true
      },
      onMove: (...args) => page.moved.push(args),
      onNew: { label: 'New page', run: () => {} },
      ...page.more,
    })
  })
  return lendTabs ? (
    <>
      <input data-autofocus="" type="search" aria-label="Find" />
      <textarea data-autofocus="tab" aria-label={page.active ?? ''} />
    </>
  ) : (
    <header>Browser's own strip</header>
  )
}

let root: Root
let host: HTMLElement
let unregister: () => void
const onActivate = vi.fn()
const onClosePage = vi.fn()
const onClosePane = vi.fn()
const onMove = vi.fn()

function Panel({ pages, front }: { pages: typeof PAGES; front: string }) {
  const [lentStore] = useState(createLentStore)
  return (
    <TooltipProvider>
      <div data-workspace-pane-id="panel">
        <PaneRow
          pages={pages}
          front={front}
          lentStore={lentStore}
          screenOptions={OPTIONS}
          extPageTitles={new Map()}
          onActivate={onActivate}
          onClosePage={onClosePage}
          onClosePane={onClosePane}
          onMove={onMove}
        />
        {pages.some(({ id }) => id === 'web') ? (
          <div data-pane-tab-shown={front === 'web' || undefined}>
            <ExtPage
              pageId="browser"
              paneId="web"
              onLendTabs={lentStore.lend}
            />
          </div>
        ) : null}
      </div>
    </TooltipProvider>
  )
}
const show = (pages = PAGES, front = 'web') =>
  act(async () => root.render(<Panel pages={pages} front={front} />))
const tabs = () => [...host.querySelectorAll<HTMLElement>('[role="tab"]')]
const names = () => tabs().map((tab) => tab.querySelector('bdi')?.textContent)
const shown = () =>
  tabs()
    .find((tab) => tab.getAttribute('aria-selected') === 'true')
    ?.querySelector('bdi')?.textContent
const click = (target: Element | null | undefined) =>
  act(async () => (target as HTMLElement).click())
const button = (label: string) =>
  host.querySelector(`button[aria-label="${label}"]`)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  page = {
    tabs: [
      { id: 'a', title: 'Harbor tours' },
      {
        id: 'b',
        title: 'Tide tables',
        mark: 'agent',
        hint: 'An agent works here',
      },
    ],
    active: 'a',
    mayClose: true,
    moved: [],
    more: {},
  }
  unregister = registerExtPage({
    id: 'browser',
    title: 'Browser',
    scope: 'browser',
    path: 'browser',
    render: Web,
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  unregister()
  host.remove()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

it('shows web pages beside the other pages of the panel', async () => {
  await show()
  expect(names()).toEqual(['IDE', 'Harbor tours', 'Tide tables'])
  expect(shown()).toBe('Harbor tours')
  expect(tabs()[2].title).toBe('Tide tables: An agent works here')
  expect(tabs()[2].querySelector('[data-tab-mark="agent"]')).not.toBeNull()
  // The page has no header of its own now.
  expect(host.textContent).not.toContain('own strip')
  expect(button('Split pane')).not.toBeNull()
  await click(button('Close panel'))
  expect(onClosePane).toHaveBeenCalledOnce()
})

it("names the page of every tab, which its keys go by", async () => {
  await show()
  expect(tabs().map((tab) => tab.dataset.paneTabId)).toEqual([
    'ide',
    'web',
    'web',
  ])
})

it('is there for one page alone once that lends, not before', async () => {
  await show([PAGES[0]], 'ide')
  expect(host.querySelector('[role="tablist"]')).toBeNull()
  await show([PAGES[1]])
  expect(names()).toEqual(['Harbor tours', 'Tide tables'])
})

it('goes to a web page, also from another page of the panel', async () => {
  await show()
  await click(tabs()[2])
  expect(shown()).toBe('Tide tables')
  expect(onActivate).not.toHaveBeenCalled()
  await show(PAGES, 'ide')
  expect(shown()).toBe('IDE')
  expect(button('Close panel')).toBeNull()
  await click(tabs()[1])
  expect(page.active).toBe('a')
  expect(onActivate).toHaveBeenCalledExactlyOnceWith('web')
})

it('closes the page with its last tab, when the person closed that', async () => {
  await show()
  await click(button('Close Harbor tours'))
  expect(names()).toEqual(['IDE', 'Tide tables'])
  expect(onClosePage).not.toHaveBeenCalled()
  // The page asks first, and the person keeps it.
  page.mayClose = false
  await click(button('Close Tide tables'))
  expect(names()).toEqual(['IDE', 'Tide tables'])
  expect(onClosePage).not.toHaveBeenCalled()
  page.mayClose = true
  await click(button('Close Tide tables'))
  expect(onClosePage).toHaveBeenCalledExactlyOnceWith('web')
})

it('keeps the page when an agent closes its last tab', async () => {
  await show()
  page.tabs = []
  await act(async () => redraw())
  expect(names()).toEqual(['IDE', 'Browser'])
  expect(onClosePage).not.toHaveBeenCalled()
})

it('moves a web page among the others, and all of them with their page', async () => {
  await show()
  const key = (target: HTMLElement, name: string) =>
    act(async () => {
      target.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: name,
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
        }),
      )
    })
  await key(tabs()[1], 'ArrowRight')
  expect(page.moved).toEqual([['a', null]])
  await key(tabs()[1], 'ArrowLeft')
  expect(onMove).toHaveBeenCalledExactlyOnceWith(1, 0)
})

it('forgets what a page lent when its worker goes', async () => {
  await show()
  await act(async () => unregister())
  expect(names()).toEqual(['IDE', 'Browser'])
})

it('leaves a page its own strip where there is no row', async () => {
  await act(async () => root.render(<ExtPage pageId="browser" />))
  expect(host.textContent).toContain('own strip')
})

const doubleClick = (target: Element) =>
  act(async () => {
    target.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
  })
const rightClick = async (target: Element) => {
  const event = new MouseEvent('contextmenu', {
    bubbles: true,
    cancelable: true,
    clientX: 40,
    clientY: 12,
  })
  await act(async () => {
    target.dispatchEvent(event)
  })
  return event
}
const menuItems = () => [
  ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
]
const field = () =>
  host.querySelector<HTMLInputElement>('input[name="tab-name"]')
/** Writes a name into the field, then presses a key. */
const write = async (name: string, key: string) => {
  const input = field()
  if (!input) throw new Error('no field')
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, name)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await act(async () => {
    input.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })
}

it('marks unsaved work before who has the tab, and says it in words', async () => {
  page.tabs = [
    {
      id: 'a',
      title: 'notes.md',
      detail: 'docs',
      unsaved: true,
      mark: 'agent',
    },
  ]
  await show([PAGES[1]])
  expect(host.querySelector('[data-tab-mark="unsaved"]')).not.toBeNull()
  expect(host.querySelector('[data-tab-mark="agent"]')).toBeNull()
  expect(tabs()[0].textContent).toContain('docs')
  expect(tabs()[0].textContent).toMatch(/unsaved/i)
})

it('keeps a preview tab at a double click, and only that', async () => {
  const onKeep = vi.fn()
  const onRename = vi.fn()
  page.tabs = [
    { id: 'a', title: 'notes.md', preview: true },
    { id: 'b', title: 'tides.md' },
  ]
  page.more = { onKeep, onRename }
  await show([PAGES[1]])
  await doubleClick(tabs()[0])
  expect(onKeep).toHaveBeenCalledExactlyOnceWith('a')
  expect(field()).toBeNull()
  await doubleClick(tabs()[1])
  expect(onKeep).toHaveBeenCalledOnce()
  expect(field()).not.toBeNull()
})

it('renames a tab at a double click', async () => {
  const onRename = vi.fn()
  page.more = { onRename }
  await show()
  await doubleClick(tabs()[1])
  expect(field()?.value).toBe('Harbor tours')
  expect(document.activeElement).toBe(field())
  await write('  Boats ', 'Enter')
  expect(onRename).toHaveBeenCalledExactlyOnceWith('a', 'Boats')
  expect(field()).toBeNull()
  // An empty name, the same one, and Escape change nothing.
  for (const [name, key] of [
    ['  ', 'Enter'],
    ['Harbor tours', 'Enter'],
    ['Boats', 'Escape'],
  ]) {
    await doubleClick(tabs()[1])
    await write(name, key)
    expect(field()).toBeNull()
  }
  expect(onRename).toHaveBeenCalledOnce()
  // A tab for a whole page keeps its name.
  await doubleClick(tabs()[0])
  expect(field()).toBeNull()
})

it("opens a page's menu for a tab, with Rename first", async () => {
  const run = vi.fn()
  const menu = vi.fn(() => [
    { id: 'copy', label: 'Copy path', run },
    { id: 'others', label: 'Close others', disabled: true, run: () => {} },
  ])
  page.more = { menu, onRename: vi.fn() }
  await show()
  expect((await rightClick(tabs()[2])).defaultPrevented).toBe(true)
  expect(menu).toHaveBeenCalledExactlyOnceWith('b')
  expect(menuItems().map((item) => item.textContent)).toEqual([
    'Rename',
    'Copy path',
    'Close others',
  ])
  await click(menuItems()[1])
  expect(run).toHaveBeenCalledOnce()
  await rightClick(tabs()[2])
  await click(menuItems()[0])
  expect(field()?.value).toBe('Tide tables')
})

it("leaves the browser's own menu to a tab whose page gives none", async () => {
  await show()
  expect((await rightClick(tabs()[1])).defaultPrevented).toBe(false)
  expect(menuItems()).toEqual([])
})

/** A click as the browser does it: the press puts the focus on the tab. */
const press = (tab: HTMLElement, pointerType = 'mouse') =>
  act(async () => {
    tab.focus()
    const event = new MouseEvent('click', { bubbles: true })
    tab.dispatchEvent(Object.assign(event, { pointerType }))
  })
const focused = () => document.activeElement?.getAttribute('aria-label')

it('hands the focus to the page after a click, once it shows the tab', async () => {
  await show()
  await press(tabs()[2])
  expect(focused()).toBe('b')
  // The one on show already, too.
  await press(tabs()[2])
  expect(focused()).toBe('b')
  // From another page of the panel: only when this one is in front.
  await show(PAGES, 'ide')
  await press(tabs()[1])
  expect(document.activeElement).toBe(tabs()[1])
  await show()
  expect(focused()).toBe('a')
})

it('keeps the focus in the row for the arrow keys and a finger', async () => {
  await show()
  tabs()[1].focus()
  await act(async () => {
    tabs()[1].dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
    )
  })
  expect(shown()).toBe('Tide tables')
  expect(document.activeElement).toBe(tabs()[2])
  await press(tabs()[1], 'touch')
  expect(shown()).toBe('Harbor tours')
  expect(document.activeElement).toBe(tabs()[1])
})

it('goes on to the page once a new name is written', async () => {
  page.more = { onRename: vi.fn() }
  await show()
  await doubleClick(tabs()[1])
  await write('Boats', 'Enter')
  expect(focused()).toBe('a')
})

it('draws only the row again when a page lends something new', async () => {
  await show()
  const before = drawn
  page.tabs = [{ id: 'a', title: 'Harbor' }]
  await act(async () => redraw())
  expect(names()).toEqual(['IDE', 'Harbor'])
  expect(drawn).toBe(before + 1)
})

it('leaves the panel open when the page says so, though the tab is gone', async () => {
  page.tabs = [{ id: 'a', title: 'notes.md' }]
  page.more = {
    onClose: async () => {
      page.tabs = []
      redraw()
      return false
    },
  }
  await show([PAGES[1]])
  await click(button('Close notes.md'))
  expect(names()).toEqual(['Browser'])
  expect(onClosePage).not.toHaveBeenCalled()
})

it('pulls no focus into the row after a close the person refused', async () => {
  page.mayClose = false
  await show()
  tabs()[1].focus()
  await act(async () => {
    tabs()[1].dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Delete', bubbles: true }),
    )
  })
  const text = host.querySelector('textarea')
  text?.focus()
  // An agent goes to the other tab.
  page.active = 'b'
  await act(async () => redraw())
  expect(shown()).toBe('Tide tables')
  expect(document.activeElement).toBe(text)
})
