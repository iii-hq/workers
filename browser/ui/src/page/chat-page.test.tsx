import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { startBrowserSession } from '../lib/browser'
import { askVisibleChat, resetVisibleChats } from '../lib/visible-chat'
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
    PageHeader: () => null,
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
vi.mock('@iii-dev/console-ui/ui-classes', () => ({ default: {} }))
vi.mock('./SavedSetsDialog', () => ({ SavedSetsDialog: () => null }))
vi.mock('./SessionView', () => ({
  SessionView: ({ session }: { session: { title: string } }) => <main>live {session.title}</main>,
}))

const page = (props: { conversationId?: string | null; tabId?: string }) =>
  renderToStaticMarkup(<BrowserPage host={{} as Host} tabId="w1" {...props} />)

beforeEach(() => {
  world.sessions = [
    { session_id: 'b1', conversation_id: 'A', title: 'Pears', url: 'https://pears.example/' },
    { session_id: 'b2', title: 'Quinces', url: 'https://quinces.example/' },
  ]
  world.stored = null
  resetVisibleChats()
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

  it("is empty beside a chat without tabs, whatever other chats' agents do", () => {
    const html = page({ conversationId: 'B' })
    expect(html).not.toContain('live ')
    expect(html).not.toContain('Pears')
    expect(html).toContain('No tabs in this chat')
    expect(html).toContain('New tab')
  })

  it('says so over a tab of another chat that was chosen', () => {
    world.stored = { B: { tab: 'b1', own: null, all: true } }
    const html = page({ conversationId: 'B' })
    expect(html).toContain('live Pears')
    expect(html).toContain('From another chat')
    expect(html).toContain('Back to this chat')
  })
})

describe("the page beside a sub-agent's conversation", () => {
  it('counts the tabs of the chat it is part of as its own, once that is known', async () => {
    expect(page({ conversationId: 'agent' })).toContain('No tabs in this chat')
    const answers = [{ meta: { metadata: { parent_session_id: 'A' } } }, { meta: {} }]
    await askVisibleChat({ call: async () => answers.shift() } as never, 'agent')
    const html = page({ conversationId: 'agent' })
    expect(html).toContain('live Pears')
    expect(html).not.toContain('From another chat')
    // What was picked there stays, under the id that was on screen.
    world.stored = { agent: { tab: 'b2', own: 'b1', all: true } }
    expect(page({ conversationId: 'agent' })).toContain('live Quinces')
  })
})

describe('the page beside a chat the console has not loaded', () => {
  it("picks nobody's tab, not even the one picked without a chat", () => {
    world.stored = 'b1'
    const html = page({ conversationId: null })
    expect(html).not.toContain('live ')
    expect(html).toContain('All tabs<i>2</i>')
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
      { preview: false, conversation_id: 'A' },
      { preview: false },
    ])
  })
})
