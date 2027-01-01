// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { SessionSearchHit } from '@/lib/sessions/api'
import type { Conversation } from '@/types/chat'
import { ChatSearch } from './ChatSearch'
import { ConversationSidebar } from './ConversationSidebar'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

const api = vi.hoisted(() => ({ searchSessions: vi.fn(), getSession: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  ...api,
}))

const chat = (id: string, title: string, more: Partial<Conversation> = {}) =>
  ({
    id,
    title,
    messages: [],
    createdAt: 1,
    updatedAt: Date.now(),
    model: 'anthropic::claude-opus-5-5',
    kind: 'user',
    workingDir: '/work/api',
    ...more,
  }) as unknown as Conversation

const CHATS = [
  chat('retries', 'Webhook retries'),
  chat('nightly', 'Nightly dependency check', { kind: 'automation' }),
]

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  window.localStorage.clear()
  vi.clearAllMocks()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
})

const named = (name: string) =>
  host.querySelector<HTMLElement>(`[aria-label="${name}"]`)
const button = (text: string) =>
  [...host.querySelectorAll<HTMLElement>('button')].find(
    (one) => one.textContent === text,
  )
const click = (target: Element | null | undefined) => {
  if (!target) throw new Error('nothing to click')
  act(
    () => void target.dispatchEvent(new MouseEvent('click', { bubbles: true })),
  )
}

function list(props: Partial<ComponentProps<typeof ConversationSidebar>> = {}) {
  act(() =>
    root.render(
      <ConversationSidebar
        conversations={CHATS}
        activeId={null}
        narrow
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        {...props}
      />,
    ),
  )
}

describe('the list as a whole page', () => {
  it('starts a chat from the floating button', () => {
    const onCreate = vi.fn()
    list({ onCreate })
    click(button('New chat'))
    expect(onCreate).toHaveBeenCalledOnce()
  })

  it('chooses whose chats it shows with the chips', () => {
    list()
    expect(named('open Webhook retries')).not.toBeNull()
    expect(named('open Nightly dependency check')).toBeNull()
    click(button('Automation'))
    expect(button('Automation')?.getAttribute('aria-pressed')).toBe('true')
    expect(named('open Webhook retries')).toBeNull()
    expect(named('open Nightly dependency check')).not.toBeNull()
    click(button('All'))
    expect(named('open Webhook retries')).not.toBeNull()
    // No chat of that kind, so no chip for it.
    expect(button('E2E')).toBeUndefined()
  })

  it('says that the filter hides every chat, and clears it', () => {
    list({ conversations: CHATS.slice(0, 1) })
    click(button('Automation'))
    expect(host.textContent).toContain('No chats match these filters.')
    click(button('Clear filters'))
    expect(named('open Webhook retries')).not.toBeNull()
  })

  it('offers importing when there are no chats', () => {
    const onImport = vi.fn()
    list({ conversations: [], onImport })
    expect(host.textContent).toContain('No chats yet')
    click(button('Import chats'))
    expect(onImport).toHaveBeenCalledOnce()
  })

  it('says what went wrong with loading, over what it has', () => {
    const onRetryLoad = vi.fn()
    list({ loadError: 'The engine did not answer', onRetryLoad })
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'Unable to load conversations',
    )
    expect(named('open Webhook retries')).not.toBeNull()
    click(button('Try again'))
    expect(onRetryLoad).toHaveBeenCalledOnce()
  })

  it('shows rows on their way while the first page loads', () => {
    list({ conversations: [], loading: true })
    expect(named('Loading conversations…')).not.toBeNull()
    expect(host.textContent).not.toContain('No chats yet')
  })

  it('does not call a project empty before the chats are read', () => {
    const chatProjects = [
      {
        id: 'p1',
        name: 'Acme API',
        color: 'blue',
        folders: ['/work/api'],
        created_at: 1,
      },
    ] as unknown as ComponentProps<typeof ConversationSidebar>['chatProjects']
    list({ conversations: [], chatProjects, loading: true })
    expect(named('Loading conversations…')).not.toBeNull()
    expect(host.textContent).not.toContain('No conversations yet')
    list({
      conversations: [],
      chatProjects,
      loadError: 'The engine did not answer',
      onRetryLoad: vi.fn(),
    })
    expect(host.textContent).not.toContain('No conversations yet')
    expect(host.textContent).not.toContain('No chats yet')
    list({ conversations: [], chatProjects })
    expect(host.textContent).toContain('No conversations yet')
  })

  it('searches in the list’s place, and comes back', () => {
    const onSelect = vi.fn()
    list({ onSelect })
    click(named('Search chats'))
    const field = host.querySelector('input')
    expect(document.activeElement).toBe(field)
    expect(named('open Webhook retries')).toBeNull()
    click(button('Cancel'))
    expect(named('open Webhook retries')).not.toBeNull()
  })
})

describe('ChatSearch', () => {
  const type = (text: string) => {
    const field = host.querySelector('input') as HTMLInputElement
    const set = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set
    act(() => {
      set?.call(field, text)
      field.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  const settle = () => act(() => vi.advanceTimersByTimeAsync(300))
  const rows = () =>
    [...host.querySelectorAll('[data-search-hit]')].map((row) =>
      row.getAttribute('data-search-hit'),
    )
  const hit = (more: Partial<SessionSearchHit>): SessionSearchHit => ({
    session_id: 'retries',
    title: 'Webhook retries',
    updated_at: 1,
    matched_in: 'content',
    title_ranges: [],
    ...more,
  })
  const onSelect = vi.fn()

  function search(live: boolean) {
    vi.useFakeTimers()
    act(() =>
      root.render(
        <ChatSearch
          conversations={CHATS}
          live={live}
          onSelect={onSelect}
          onCancel={vi.fn()}
        />,
      ),
    )
  }

  it('finds titles on hand without an engine', () => {
    search(false)
    type('NIGHT')
    expect(rows()).toEqual(['nightly'])
    expect(host.querySelector('mark')?.textContent).toBe('Night')
    expect(api.searchSessions).not.toHaveBeenCalled()
  })

  it('shows the message that matched and opens its chat', async () => {
    api.searchSessions.mockResolvedValue([
      hit({
        snippet: {
          entry_id: 'e1',
          role: 'assistant',
          text: 'Add jitter to the backoff',
          ranges: [[4, 10]],
        },
      }),
    ])
    search(true)
    type('jitter')
    await settle()
    expect(api.searchSessions).toHaveBeenCalledWith('jitter', { limit: 100 })
    expect(rows()).toEqual(['retries'])
    expect(host.querySelector('mark')?.textContent).toBe('jitter')
    click(host.querySelector('[data-search-hit]'))
    expect(onSelect).toHaveBeenCalledWith('retries')
  })

  it('counts a match it could not read', async () => {
    api.searchSessions.mockResolvedValue([hit({ session_id: 'gone' })])
    api.getSession.mockRejectedValue(new Error('timeout'))
    search(true)
    type('zebra')
    await settle()
    expect(host.textContent).toContain('Couldn’t load a matching chat.')
    expect(host.textContent).not.toContain('No results')
  })

  it('says when nothing matches', async () => {
    api.searchSessions.mockResolvedValue([])
    search(true)
    type('zebra')
    await settle()
    expect(host.textContent).toContain('No results for “zebra”')
    click(button('Clear search'))
    expect(host.querySelector('input')?.value).toBe('')
  })

  it('falls back to titles, and says so, when the search fails', async () => {
    api.searchSessions.mockRejectedValue(new Error('down'))
    search(true)
    type('webhook')
    await settle()
    expect(rows()).toEqual(['retries'])
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'Couldn’t search the messages.',
    )
  })
})
