import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { startBrowserSession } from '../lib/browser'
import { askChatPath, resetChatPaths } from '../lib/chat-paths'
import { BrowserPage } from './index'

const world = vi.hoisted(() => ({
  sessions: [] as unknown[],
  stored: null as unknown,
}))

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Badge: ({ children }: { children?: ReactNode }) => <i>{children}</i>,
    Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
    IconButton: () => null,
    PageHeader: ({ title }: { title: ReactNode }) => <header>{title}</header>,
    PageShell: Plain,
    StatusPanel: ({ headline, action }: { headline: ReactNode; action?: ReactNode }) => (
      <div>
        {headline}
        {action}
      </div>
    ),
  }
})
vi.mock('@iii-dev/console-ui/hooks', () => ({
  useContainerNarrow: () => ({ ref: () => {}, narrow: false }),
  usePaneState: () => [world.stored, () => {}],
  useWorkerLive: () => ({
    data: world.sessions,
    loading: false,
    error: null,
    live: true,
    refresh: () => {},
  }),
}))
vi.mock('@iii-dev/console-ui/format', () => ({ copyText: async () => true }))
vi.mock('@iii-dev/console-ui/ui-classes', () => ({ default: {} }))
vi.mock('./SavedSetsDialog', () => ({ SavedSetsDialog: () => null }))
vi.mock('./SessionView', () => ({
  SessionView: ({ session }: { session: { title: string } }) => <main>live {session.title}</main>,
}))

const page = (props: Partial<PageRenderProps>) =>
  renderToStaticMarkup(<BrowserPage host={{} as Host} tabId="w1" {...props} />)

beforeEach(() => {
  world.sessions = [
    { session_id: 'b1', conversation_id: 'A', title: 'Pears', url: 'https://pears.example/' },
    { session_id: 'b2', title: 'Quinces', url: 'https://quinces.example/' },
  ]
  world.stored = null
  resetChatPaths()
})

describe('the page beside a chat', () => {
  it("shows that chat's tab and counts the rest", () => {
    const html = page({ conversationId: 'A' })
    expect(html).toContain('live Pears')
    expect(html).not.toContain('Quinces')
    expect(html).toContain('All tabs<i>2</i>')
    // Outside the tab list, whose Delete key closes the selected tab.
    expect(html).toContain('<div class="br-ui-tabstrip-scroll" role="tablist"')
    expect(html).toContain('</div><button type="button">All tabs')
  })

  it("is empty beside a chat without tabs, whatever other chats' agents do", async () => {
    await askChatPath({ call: async () => ({ meta: {} }) } as never, 'A')
    const html = page({ conversationId: 'B' })
    expect(html).not.toContain('live ')
    expect(html).not.toContain('Pears')
    expect(html).toContain('No tabs in this chat')
    expect(html).toContain('New tab')
  })

  it('says so over a tab of another chat that was chosen', async () => {
    world.stored = { B: { tab: 'b1', own: null, all: true } }
    expect(page({ conversationId: 'B' })).toContain('is not known yet')
    await askChatPath({ call: async () => ({ meta: {} }) } as never, 'A')
    const html = page({ conversationId: 'B' })
    expect(html).toContain('live Pears')
    expect(html).toContain('From another chat')
    expect(html).toContain('Back to this chat')
  })
})

describe("a sub-agent's tab", () => {
  it('shows beside the chat it is part of, marked, once that is known', async () => {
    world.sessions = [
      { session_id: 'b1', conversation_id: 'agent', title: 'Pears', url: 'https://pears.example/' },
    ]
    // Until then nobody claims that the chat has none.
    const before = page({ conversationId: 'A' })
    expect(before).toContain('Some tabs may be from this chat')
    expect(before).not.toContain('No tabs in this chat')
    const answers = [{ meta: { metadata: { parent_session_id: 'A' } } }, { meta: {} }]
    await askChatPath({ call: async () => answers.shift() } as never, 'agent')
    const html = page({ conversationId: 'A' })
    expect(html).toContain('live Pears')
    expect(html).toContain('aria-label="From a sub-agent"')
    expect(html).not.toContain('Back to this chat')
    expect(page({ conversationId: 'agent' })).not.toContain('From a sub-agent')
  })
})

describe('the page beside a chat the console has not loaded', () => {
  it("picks nobody's tab, not even the one picked without a chat", () => {
    world.stored = 'b1'
    const html = page({ conversationId: null })
    expect(html).not.toContain('live ')
    expect(html).toContain('All tabs<i>2</i>')
    expect(html).not.toContain('No tabs in this chat')
  })
})

describe('the page without a chat', () => {
  it('shows every tab, as in the standalone shell', () => {
    for (const props of [{}, { conversationId: 'B', tabId: '' }, { conversationId: null, tabId: '' }]) {
      const html = page(props)
      expect(html).toContain('live Pears')
      expect(html).toContain('Quinces')
      expect(html).not.toContain('All tabs')
    }
  })
})

describe('opening a tab', () => {
  it('names the chat only when there is one', async () => {
    const iii = { call: vi.fn(async () => null) }
    await startBrowserSession(iii as never, { preview: false, conversationId: 'A' })
    await startBrowserSession(iii as never, { preview: false, conversationId: null })
    expect(iii.call.mock.calls.map((call: unknown[]) => call[1])).toEqual([
      { preview: false, conversation_id: 'A', by: 'person' },
      { preview: false, by: 'person' },
    ])
  })
})

describe('the page in a panel whose row takes its tabs', () => {
  it('draws neither a strip nor a header, and its page as before', () => {
    const html = page({ conversationId: 'A', lendTabs: () => {} })
    expect(html).not.toContain('role="tablist"')
    expect(html).not.toContain('<header>')
    expect(html).toContain('live Pears')
  })

  it('draws both where there is no such row', () => {
    const html = page({ conversationId: 'A' })
    expect(html).toContain('role="tablist"')
    expect(html).toContain('<header>Browser</header>')
  })

  it('keeps the way to the other tabs and the settings on the empty page', () => {
    world.sessions = world.sessions.slice(1)
    const html = page({ conversationId: 'A', lendTabs: () => {}, openConfiguration: () => {} })
    expect(html).toContain('All tabs')
    expect(html).toContain('Settings')
  })
})
