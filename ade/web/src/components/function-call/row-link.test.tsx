// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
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
) {
  slots.injected.length = 0
  slots.injected.push({
    scope: 'demo',
    path: 'demo/page.js',
    renderer: {
      id: 'demo/page.js#test',
      isMatch: () => true,
      tryRender: () => null,
      rowSummary: () => summary,
    },
  })
  const message: FunctionCallMessage = {
    id: 'm1',
    role: 'function-call',
    functionId: 'demo::read',
    createdAt: 0,
    input: { id: 'x' },
    output: { content: [], details: null },
    ...extra,
  }
  act(() => root.render(<FunctionCallCard message={message} />))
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

  it('opens a file at its line, and says why when it cannot', async () => {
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
      'Read a.ts\nWaiting for your approval · See how it retries',
    )
  })

  it("does not open another machine's file here", () => {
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
