// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { parseContextItems } from '@/lib/backend/context-items'
import { resetFoldedGroups } from '@/lib/context-groups'
import { getChatMessageFocus, resetTraceLinksForTests } from '@/lib/trace-links'
import type { Conversation, Message } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: vi.fn() }))

import { ChatContextPanel } from './ChatContextPanel'

const items = parseContextItems({
  session_id: 'main',
  message_count: 400,
  generated_at_ms: 1,
  subagents: [],
  pull_requests: [
    {
      repo: 'acme/web',
      number: 482,
      url: 'https://github.com/acme/web/pull/482',
      title: 'Retry webhook deliveries',
      state: 'merged',
      checks: 'passing',
      entry_id: 'e-pr',
      source: 'created',
    },
  ],
  links: [
    {
      url: 'https://docs.example.com/webhooks/retries',
      host: 'docs.example.com',
      title: 'Webhook retry guidance',
      entry_id: 'e-old',
      count: 1,
    },
  ],
  attachments: [
    {
      attachment_id: 'att-1',
      name: 'delivery-log.txt',
      mime: 'text/plain',
      size: 49_152,
      direction: 'sent',
      entry_id: 'e-att',
    },
  ],
  images: [
    {
      attachment_id: 'img-1',
      mime: 'image/png',
      direction: 'sent',
      entry_id: 'e-i1',
      block_index: 0,
    },
    {
      attachment_id: 'img-2',
      mime: 'image/png',
      direction: 'received',
      entry_id: 'e-i2',
      block_index: 0,
    },
  ],
  side_chats: [],
  truncated: {},
})

function chat(extra: Partial<Conversation> = {}): Conversation {
  return {
    id: 'main',
    title: 'main',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
}

let root: Root | null = null
let container: HTMLElement | null = null

async function render(
  conversation: Conversation,
  extra: Partial<Parameters<typeof ChatContextPanel>[0]> = {},
) {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  await update(conversation, extra)
  return container
}

async function update(
  conversation: Conversation,
  extra: Partial<Parameters<typeof ChatContextPanel>[0]> = {},
) {
  await act(async () => {
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={conversation}
          conversations={[conversation]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={vi.fn()}
          onOpenConversation={vi.fn()}
          shellAvailable={false}
          githubAvailable={false}
          {...extra}
        />
      </TooltipProvider>,
    )
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

const sectionLabels = (view: HTMLElement) =>
  [...view.querySelectorAll('section[data-reorder-item]')]
    .filter((s) => !(s as HTMLElement).hidden)
    .map((s) => s.getAttribute('aria-label'))

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  mocks.call.mockReset()
  mocks.call.mockImplementation((fn: string) =>
    fn === 'ade::context::list'
      ? Promise.resolve({ items: [] })
      : new Promise(() => {}),
  )
})

afterEach(() => {
  act(() => root?.unmount())
  container?.remove()
})

describe('the context pane reading harness::context-items (D10, D11)', () => {
  it('lists what the engine gathered, beyond the loaded transcript, common sections first', async () => {
    // Nothing loaded mentions these: they come from the engine's lists.
    const view = await render(chat(), { items })
    expect(sectionLabels(view)).toEqual([
      'Pull requests and issues',
      'Links',
      'Attachments',
      'Images',
      'Tracking',
      'Project',
    ])
    const text = view.textContent ?? ''
    expect(text).toContain('#482')
    expect(text).toContain('Retry webhook deliveries')
    expect(text).toContain('Webhook retry guidance')
    expect(text).toContain('https://docs.example.com/webhooks/retries')
    expect(text).toContain('delivery-log.txt')
    expect(text).toContain('48kb')
    expect(text).toContain('Sent')
    expect(
      view.querySelectorAll('[data-image-grid] [data-direction]'),
    ).toHaveLength(2)
    expect(view.querySelector('[data-direction="received"]')).not.toBeNull()
  })

  it('falls back to its own parse of the loaded transcript without them', async () => {
    const say: Message = {
      id: 'e-1:0',
      role: 'assistant',
      content:
        'see https://example.com/local and https://github.com/o/r/pull/7',
      createdAt: 1,
    }
    const view = await render(chat({ messages: [say] }), { items: null })
    const text = view.textContent ?? ''
    expect(text).toContain('example.com')
    expect(text).not.toContain('Webhook retry guidance')
    expect(sectionLabels(view)).toContain('Links')
  })

  it('draws a pull request the engine could not read (no github worker) without a state', async () => {
    const view = await render(chat(), {
      items: parseContextItems({
        session_id: 'main',
        pull_requests: [
          {
            repo: 'acme/web',
            number: 483,
            url: 'https://github.com/acme/web/pull/483',
            entry_id: 'e-1',
            source: 'created',
          },
        ],
      }),
    })
    const text = view.textContent ?? ''
    expect(text).toContain('#483')
    expect(text).toContain('Created here')
    expect(view.querySelector('[data-pr-state]')).toBeNull()
    expect(text).not.toContain('Open')
  })

  it('names a sub-agent once when its title is its display name', async () => {
    const child = (session_id: string, title: string, display: string) => ({
      session_id,
      title,
      display,
      status: 'done',
      started_at_ms: 1,
      descendants: 0,
    })
    const view = await render(chat(), {
      items: parseContextItems({
        session_id: 'main',
        subagents: [
          child('s-1', 'Count files', 'Count files'),
          child('s-2', 'Read the retry code', 'Explore'),
        ],
      }),
    })
    const text = view.textContent ?? ''
    expect(text.split('Count files')).toHaveLength(2)
    expect(text).toContain('ExploreRead the retry code')
  })

  it('names a loaded sub-agent once too, and by its new title', async () => {
    const child = (id: string, extra: Partial<Conversation>) =>
      chat({ id, parentId: 'main', status: 'done', ...extra })
    const main = chat()
    const view = await render(main, {
      conversations: [
        main,
        child('s-1', {
          title: 'Count files',
          subagentAppearance: { name: 'Count files' },
        }),
        child('s-2', {
          title: 'Retry code',
          titleManual: true,
          subagentAppearance: { name: 'Read notes' },
        }),
        child('s-3', {
          title: 'Read the login',
          subagentAppearance: { name: 'Explore' },
        }),
      ],
    })
    const text = view.textContent ?? ''
    expect(text.split('Count files')).toHaveLength(2)
    expect(text.split('Retry code')).toHaveLength(2)
    expect(text).not.toContain('Read notes')
    expect(text).toContain('ExploreRead the login')
  })

  it("keeps the engine's pull requests when gh in the folder reads none", async () => {
    // gh runs (the shell worker is there) but never answers for these PRs:
    // the engine's rows still list them.
    const view = await render(chat({ workingDir: '/work/acme' }), {
      items,
      shellAvailable: true,
      githubAvailable: true,
    })
    expect(view.textContent).toContain('#482')
    expect(
      view.querySelector('section[aria-label="Pull requests and issues"]'),
    ).not.toBeNull()
  })

  it('shows one as open again that was reopened since the engine saw it closed', async () => {
    let github = 'OPEN'
    mocks.call.mockImplementation(async (fn: string, payload) => {
      if (fn === 'ade::context::list') return { items: [] }
      const verb = payload?.args?.[1]
      // The list gets no answer; the read when the menu opens does.
      if (fn !== 'github::exec' || verb !== 'view' || !github)
        throw new Error(fn)
      return {
        value: {
          exit_code: 0,
          stdout: JSON.stringify({ state: github }),
          stderr: '',
        },
      }
    })
    const engine = (state: string) => ({
      items: parseContextItems({
        ...items,
        pull_requests: [{ ...items.pull_requests[0], state }],
      }),
      githubAvailable: true,
    })
    github = ''
    const view = await render(chat(), engine('closed'))
    const state = () =>
      view.querySelector('[data-pr-state]')?.getAttribute('data-pr-state')
    const menu = async () => {
      const trigger = view.querySelector<HTMLButtonElement>(
        'button[aria-label="Actions for acme/web#482"]',
      )
      await act(async () => trigger?.click())
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
    }
    expect(state()).toBe('closed')
    github = 'OPEN'
    await menu()
    expect(state()).toBe('open')
    // The engine's word is the old one still, until it has seen it open.
    await update(chat(), engine('closed'))
    expect(state()).toBe('open')
    await update(chat(), engine('open'))
    await update(chat(), engine('closed'))
    expect(state()).toBe('closed')
  })

  it('says when nothing was gathered yet', async () => {
    const view = await render(chat(), {
      items: parseContextItems({ session_id: 'main' }),
    })
    expect(view.textContent).toContain('Nothing gathered yet')
    expect(view.textContent).toContain(
      'Links, files, images, agents and pull requests from this conversation show up here.',
    )
  })

  it('offers Show in conversation with the entry, for an entry far back', async () => {
    const onShow = vi.fn()
    const view = await render(chat(), {
      items,
      onShowInConversation: onShow,
    })
    const trigger = view.querySelector(
      'button[aria-label="Actions for https://docs.example.com/webhooks/retries"]',
    ) as HTMLButtonElement
    expect(trigger).not.toBeNull()
    await act(async () => {
      trigger.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
      trigger.click()
    })
    const item = [...document.querySelectorAll('[role="menuitem"]')].find(
      (el) => el.textContent?.includes('Show in conversation'),
    ) as HTMLElement | undefined
    expect(item).toBeDefined()
    await act(async () => {
      item?.click()
    })
    expect(onShow).toHaveBeenCalledWith({
      entryId: 'e-old',
      messageId: undefined,
    })
  })

  it("opens a sub-agent's conversation at the entry for a link only it fetched", async () => {
    resetTraceLinksForTests()
    const onShow = vi.fn()
    const onOpen = vi.fn()
    const view = await render(chat(), {
      items: parseContextItems({
        session_id: 'main',
        links: [
          {
            url: 'https://nodejs.org/en/about/previous-releases',
            host: 'nodejs.org',
            title: 'Node.js Releases',
            source: 'fetched',
            session_id: 's_child',
            entry_id: 'e_t_ebf9_toolu_f866',
            count: 1,
          },
          {
            url: 'https://docs.example.com/webhooks/retries',
            host: 'docs.example.com',
            source: 'fetched',
            // The conversation's own id: its own transcript.
            session_id: 'main',
            entry_id: 'e-own',
            count: 1,
          },
        ],
      }),
      onShowInConversation: onShow,
      onOpenConversation: onOpen,
    })
    const choose = async (url: string) => {
      const trigger = view.querySelector(
        `button[aria-label="Actions for ${url}"]`,
      ) as HTMLButtonElement
      expect(trigger).not.toBeNull()
      await act(async () => {
        trigger.dispatchEvent(
          new PointerEvent('pointerdown', { bubbles: true }),
        )
        trigger.click()
      })
      const item = [...document.querySelectorAll('[role="menuitem"]')].find(
        (el) => el.textContent?.includes('Show in conversation'),
      ) as HTMLElement | undefined
      expect(item).toBeDefined()
      await act(async () => {
        item?.click()
      })
    }

    await choose('https://nodejs.org/en/about/previous-releases')
    expect(onOpen).toHaveBeenCalledWith('s_child')
    expect(onShow).not.toHaveBeenCalled()
    expect(getChatMessageFocus()).toMatchObject({
      sessionId: 's_child',
      entryId: 'e_t_ebf9_toolu_f866',
    })

    await choose('https://docs.example.com/webhooks/retries')
    expect(onShow).toHaveBeenCalledWith({ entryId: 'e-own' })
    expect(onOpen).toHaveBeenCalledTimes(1)
  })

  it('filters to one section from a phone chip', async () => {
    const view = await render(chat(), { items, phone: true })
    const chips = [...view.querySelectorAll('[role="toolbar"] button')].map(
      (b) => b.textContent,
    )
    // Empty sections have no chip.
    expect(chips).toEqual(['All', 'PRs1', 'Links1', 'Files1', 'Images2'])
    await act(async () => {
      ;(
        [...view.querySelectorAll('[role="toolbar"] button')].find(
          (b) => b.textContent === 'Links1',
        ) as HTMLButtonElement
      ).click()
    })
    expect(sectionLabels(view)).toEqual(['Links'])
  })
})
