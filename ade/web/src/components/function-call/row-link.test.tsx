// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FileNavigationEnabledContext } from '@/lib/file-navigation'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import { subscribePanelOpen } from '@/lib/panel-context'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRowSummary } from '@/types/injectable-ui'
import { FunctionCallCard } from './FunctionCallCard'
import { normalizeRowSummary } from './row-summary'

const slots = vi.hoisted(() => ({
  injected: [] as RegisteredRenderer[],
  pages: new Set<string>(),
  openFile: undefined as ((ref: unknown) => Promise<void>) | undefined,
}))

vi.mock('@/lib/ui-slots', async (original) => ({
  ...(await original<typeof import('@/lib/ui-slots')>()),
  useExtRenderers: () => slots.injected,
  getExtPage: (id: string) => (slots.pages.has(id) ? { id } : undefined),
}))
vi.mock('@/lib/file-navigation', async (original) => ({
  ...(await original<typeof import('@/lib/file-navigation')>()),
  useOpenMessageFile: () => slots.openFile,
}))

let root: Root
let host: HTMLElement

function show(
  summary: FunctionCallRowSummary,
  extra: Partial<FunctionCallMessage> = {},
  filesOpen = true,
) {
  // A new list, as from the registry: the row remembers its words by it.
  slots.injected = [
    {
      scope: 'demo',
      path: 'demo/page.js',
      renderer: {
        id: 'demo/page.js#test',
        isMatch: () => true,
        tryRender: () => null,
        rowSummary: () => summary,
      },
    },
  ]
  const message: FunctionCallMessage = {
    id: 'm1',
    role: 'function-call',
    functionId: 'demo::read',
    createdAt: 0,
    input: { id: 'x' },
    output: { content: [], details: null },
    ...extra,
  }
  act(() =>
    root.render(
      <FileNavigationEnabledContext.Provider value={filesOpen}>
        <FunctionCallCard message={message} />
      </FileNavigationEnabledContext.Provider>,
    ),
  )
}
const link = () => host.querySelector<HTMLElement>('.chat-tool-row__link')
const toggle = () =>
  host.querySelector<HTMLElement>('[data-message-action="toggle"]')
const title = () => host.querySelector('.chat-tool-row__title')?.textContent

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.matchMedia ??= vi.fn(() => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia
  slots.pages.clear()
  slots.openFile = undefined
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

describe('the link on a row', () => {
  it('opens the chat it names and leaves the row closed', () => {
    const open = vi.fn()
    const stop = setMentionSessionOpener(open)
    show({
      title: 'Read Fix login bug',
      link: { text: 'Fix login bug', to: { session: 's1' } },
    })
    expect(title()).toBe('Read Fix login bug')
    expect(link()?.textContent).toBe('Fix login bug')
    act(() => link()?.click())
    expect(open).toHaveBeenCalledWith('s1')
    expect(toggle()?.getAttribute('aria-expanded')).toBe('false')
    stop()
  })

  it('is not inside the toggle, which still opens the row and is named', () => {
    const stop = setMentionSessionOpener(() => {})
    show({ title: 'Read A', link: { text: 'A', to: { session: 's1' } } })
    expect(toggle()?.contains(link())).toBe(false)
    const label = toggle()?.getAttribute('aria-labelledby') ?? ''
    expect(document.getElementById(label)?.textContent).toBe('Read A')
    act(() => toggle()?.click())
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
    stop()
  })

  it('names the toggle by the whole text of the row', () => {
    const stop = setMentionSessionOpener(() => {})
    show({
      title: 'Read A',
      subtitle: '3 lines',
      link: { text: 'A', to: { session: 's1' } },
    })
    const label = toggle()?.getAttribute('aria-labelledby') ?? ''
    expect(document.getElementById(label)?.textContent).toBe('Read A3 lines')
    stop()
  })

  it("opens a worker's page with its context", () => {
    slots.pages.add('kanban')
    const opened = vi.fn()
    const stop = subscribePanelOpen(opened)
    show({
      title: 'Moved Ship it',
      link: { text: 'Ship it', to: { page: 'kanban', context: { card: 7 } } },
    })
    act(() => link()?.click())
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({ pageId: 'kanban', context: { card: 7 } }),
    )
    stop()
  })

  it('keeps a failure to the thing that was clicked', async () => {
    slots.pages.add('ide')
    const failing: ((cause: Error) => void)[] = []
    slots.openFile = vi.fn(
      () => new Promise<void>((_, reject) => failing.push(reject)),
    )
    const read = (file: string) =>
      show({ title: `Read ${file}`, link: { text: file, to: { file } } })
    const alert = () => host.querySelector('[role="alert"]')?.textContent
    read('/a')
    await act(async () => link()?.click())
    await act(async () => failing[0](new Error('No /a.')))
    expect(alert()).toBe('No /a.')
    read('/b')
    expect(alert()).toBeUndefined()
    // Back again: that try is over.
    read('/a')
    expect(alert()).toBeUndefined()
    // It comes only after the row went on, where another failed meanwhile.
    await act(async () => link()?.click())
    read('/b')
    await act(async () => link()?.click())
    await act(async () => failing[2](new Error('No /b.')))
    await act(async () => failing[1](new Error('Too late.')))
    expect(alert()).toBe('No /b.')
    read('/a')
    expect(alert()).toBeUndefined()
    // The same without a failure in between.
    await act(async () => link()?.click())
    read('/b')
    await act(async () => failing[3](new Error('Too late.')))
    expect(alert()).toBeUndefined()
    read('/a')
    expect(alert()).toBeUndefined()
    // Two clicks: only the last one counts.
    await act(async () => link()?.click())
    await act(async () => link()?.click())
    await act(async () => failing[4](new Error('Too late.')))
    expect(alert()).toBeUndefined()
    await act(async () => failing[5](new Error('No /a again.')))
    // The IDE left meanwhile: the name is plain text, and the reason stays.
    slots.pages.delete('ide')
    read('/a')
    expect(link()).toBeNull()
    expect(alert()).toBe('No /a again.')
    show(
      { title: 'Read /a', link: { text: '/a', to: { file: '/a' } } },
      { output: undefined, pendingApproval: true },
    )
    expect(alert()).toBeUndefined()
    expect(host.textContent).toContain('Waiting for your approval')
  })

  it("opens a file named by way of the IDE's page as a file", () => {
    slots.pages.add('ide')
    slots.openFile = vi.fn(async () => {})
    const opened = vi.fn()
    const stop = subscribePanelOpen(opened)
    const summary = {
      title: 'Read a.ts',
      link: {
        text: 'a.ts',
        to: {
          page: 'ide',
          context: { type: 'file', path: '/repo/a.ts', line: 4 },
        },
      },
    }
    show(summary)
    act(() => link()?.click())
    expect(slots.openFile).toHaveBeenCalledWith({
      path: '/repo/a.ts',
      range: { from: 4, to: 4 },
    })
    expect(opened).not.toHaveBeenCalled()
    show(summary, { calledNamespace: 'laptop' })
    expect(link()).toBeNull()
    stop()
  })

  it('opens a file at its line, and says why when it cannot', async () => {
    slots.pages.add('ide')
    slots.openFile = vi.fn(async () => {
      throw new Error('The IDE is not available.')
    })
    show({
      title: 'Read a.ts',
      link: { text: 'a.ts', to: { file: '/repo/a.ts', line: 4 } },
    })
    await act(async () => link()?.click())
    expect(slots.openFile).toHaveBeenCalledWith({
      path: '/repo/a.ts',
      range: { from: 4, to: 4 },
    })
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      'The IDE is not available.',
    )
    // The toggle covers the line, so its tooltip has to be the same one.
    expect(toggle()?.title).toBe('Read a.ts\nThe IDE is not available.')
  })

  it("has the agent's description in the tooltip of the toggle", () => {
    slots.pages.add('ide')
    slots.openFile = vi.fn(async () => {})
    const summary = {
      title: 'Read a.ts',
      link: { text: 'a.ts', to: { file: '/repo/a.ts' } },
    }
    show(summary, { description: 'See how it retries' })
    expect(toggle()?.title).toBe('Read a.ts\nSee how it retries')
    show(summary, {
      description: 'See how it retries',
      output: undefined,
      pendingApproval: true,
    })
    expect(toggle()?.title).toBe(
      'Read a.ts\nWaiting for your approval · Agent says: See how it retries',
    )
  })

  it('is none when the closed row leaves out what it names', () => {
    const url = 'https://me:hunter2@example.com/docs'
    const summary = { title: `Fetched ${url}`, link: { text: url, to: { url } } }
    show(summary)
    expect(link()).toBeNull()
    expect(host.innerHTML).not.toContain('hunter2')
    expect(host.textContent).toContain('example.com/docs')
    // The rest of a title can lose something, too.
    show({
      title: 'Ran API_KEY=hunter2 make in a.ts',
      link: { text: 'a.ts', to: { url: 'https://example.com/a.ts' } },
    })
    expect(link()?.textContent).toBe('a.ts')
    expect(host.innerHTML).not.toContain('hunter2')
    expect(toggle()?.title).toBe('Ran API_KEY=••• make in a.ts')
  })

  it('is none when its address holds what a closed row leaves out', () => {
    for (const url of [
      'https://me:hunter2@example.com/docs',
      'https://example.com/docs?token=hunter2',
    ]) {
      const summary = {
        title: 'Fetched the docs',
        link: { text: 'the docs', to: { url } },
      }
      show(summary)
      expect(title()).toBe('Fetched the docs')
      expect(link()).toBeNull()
      expect(host.innerHTML).not.toContain('hunter2')
      // The opened call shows it whole, as its request does.
      act(() => toggle()?.click())
      expect(link()?.getAttribute('href')).toBe(url)
      act(() => toggle()?.click())
    }
  })

  it('names a file as plain text where the chat opens none', () => {
    slots.openFile = vi.fn(async () => {})
    const summary = {
      title: 'Read a.ts',
      link: { text: 'a.ts', to: { file: '/repo/a.ts' } },
    }
    show(summary)
    expect(link()).toBeNull()
    slots.pages.add('ide')
    show(summary, {}, false)
    expect(link()).toBeNull()
    show(summary)
    expect(link()?.textContent).toBe('a.ts')
  })

  it("does not open another machine's file here", () => {
    slots.pages.add('ide')
    slots.openFile = vi.fn(async () => {})
    const to = { file: '/etc/hosts' }
    show(
      { title: 'Read hosts', link: { text: 'hosts', to } },
      { calledNamespace: 'laptop' },
    )
    expect(title()).toBe('Read hosts')
    expect(link()).toBeNull()
  })

  it('opens a web address in a new tab', () => {
    show({
      title: 'Fetched example.com',
      link: { text: 'example.com', to: { url: 'https://example.com/a' } },
    })
    expect(link()?.getAttribute('href')).toBe('https://example.com/a')
    expect(link()?.getAttribute('rel')).toBe('noopener noreferrer')
  })

  it.each([
    ['no chat surface', { session: 's1' }],
    ['no such page', { page: 'gone' }],
    ['no file navigation', { file: '/a' }],
  ] as const)('stays plain text with %s', (_, to) => {
    show({ title: 'Read A', link: { text: 'A', to } })
    expect(title()).toBe('Read A')
    expect(link()).toBeNull()
  })
})

describe('normalizeRowSummary: the link', () => {
  const linkOf = (value: unknown, title = 'Read A') =>
    normalizeRowSummary({ title, link: value })?.link

  it('drops what the host cannot use and keeps the title', () => {
    for (const bad of [
      { text: 'B', to: { session: 's' } },
      { text: 'A', to: { url: 'javascript:alert(1)' } },
      { text: 'A', to: { url: 'https://me:pw@example.com' } },
      { text: 'A', to: { session: ' ' } },
      { text: ' ', to: { session: 's' } },
      { text: 'A', to: {} },
      { text: 'A' },
      'A',
    ]) {
      expect(normalizeRowSummary({ title: 'Read A', link: bad })).toEqual({
        title: 'Read A',
      })
    }
  })

  it('follows the title onto one line', () => {
    expect(
      linkOf({ text: 'A\n b', to: { session: 's' } }, 'Read A\n b')?.text,
    ).toBe('A b')
  })

  it('drops a line that is not one', () => {
    expect(linkOf({ text: 'A', to: { file: '/a', line: 0 } })?.to).toEqual({
      file: '/a',
    })
  })
})
