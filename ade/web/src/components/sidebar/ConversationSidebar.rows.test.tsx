// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { BUILT_IN_HARNESS, setHarnessCatalogForTests } from '@/lib/harnesses'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import {
  arrangeSidebarRows,
  parseAgentRowChange,
} from '@/lib/sidebar-row-arrange'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
} from '@/lib/sidebar-row-layout'
import {
  readSidebarRowLayout,
  saveSidebarRowLayout,
  takeAgentRows,
  undoAgentRows,
} from '@/lib/sidebar-row-layout-store'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'
import { conversationBadges } from './conversation-badges'

const VIEW_KEY = 'iii-chat-list-view'

const acme: ChatProject = {
  id: 'prj_acme',
  name: 'acme-web',
  color: 'teal',
  folders: ['/home/u/acme'],
  created_at_ms: 0,
  updated_at_ms: 0,
}

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

const list = [
  chat('Webhooks', {
    projectId: 'prj_acme',
    status: 'working',
    harness: 'agent',
  }),
  chat('Research', { parentId: 'Webhooks', status: 'working' }),
  chat('Loose'),
]

let root: Root
let host: HTMLElement

function render(
  view: Record<string, unknown>,
  props: Partial<Parameters<typeof ConversationSidebar>[0]> = {},
) {
  localStorage.setItem('iii-chat-grouping-chosen', '1')
  localStorage.setItem(
    VIEW_KEY,
    JSON.stringify({ kinds: ['user'], sort: 'activity', ...view }),
  )
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={list}
          activeId={null}
          chatProjects={[acme]}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
}

const row = (title: string) =>
  host.querySelector(`[aria-label="open ${title}"]`) as HTMLElement
const variant = (title: string) => row(title).getAttribute('data-row-variant')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({ harnesses: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      { ...BUILT_IN_HARNESS, id: 'agent', name: 'Agent' },
    ],
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  localStorage.clear()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

describe('the chats of saved schedules', () => {
  const conversations = [
    chat('Loose'),
    chat('Digest', {
      kind: 'automation',
      sessionMetadata: { cron_schedule: 'a1' },
    }),
  ]

  it('are listed in a view saved before their tick, and not once it is off', () => {
    render({ grouping: 'recent' }, { conversations })
    expect(row('Digest')).not.toBeNull()
    act(() => root.unmount())
    root = createRoot(host)
    render({ grouping: 'recent', schedules: false }, { conversations })
    expect(row('Digest')).toBeNull()
    expect(row('Loose')).not.toBeNull()
  })
})

describe('the chat list’s row forms', () => {
  it('gives a view saved before the setting detailed rows', () => {
    render({ grouping: 'recent' })
    expect(variant('Webhooks')).toBe('card')
    expect(row('Webhooks').textContent).toContain('acme-web')
    expect(row('Webhooks').querySelector('[data-logo]')).not.toBeNull()
    expect(row('Webhooks').getAttribute('aria-description')).toBe(
      'working: thinking, in acme-web',
    )
  })

  it('keeps a sub-agent on one line, and counts it on its chat', () => {
    render({ grouping: 'recent' })
    expect(variant('Research')).toBe('folder')
    expect(
      row('Webhooks').querySelector('[aria-label="1 sub-agent running"]'),
    ).not.toBeNull()
  })

  it('keeps a column for carets only among one-line rows that have one', () => {
    const places = () =>
      host.querySelectorAll('[data-caret-placeholder]').length
    render({ grouping: 'recent' })
    // The only caret leads a card.
    expect(places()).toBe(0)
    act(() => root.unmount())
    root = createRoot(host)
    render({ grouping: 'recent', rows: 'compact' })
    // The sub-agent and the other chat, beside the one with a caret.
    expect(places()).toBe(2)
  })

  it('does not repeat the project under its header', () => {
    render({ grouping: 'project' })
    expect(row('Webhooks').textContent).not.toContain('acme-web')
    // Under that header, as where no header names one, it names its harness.
    for (const title of ['Webhooks', 'Loose']) {
      expect(variant(title)).toBe('card')
      const top = row(title).querySelector('[data-row-line="top"]')
      expect(top?.querySelector('[data-harness-name]')).not.toBeNull()
    }
  })

  describe('for a chat without a project', () => {
    const lines = () =>
      [...row('Loose').querySelectorAll('[data-row-line]')].map((line) =>
        line.getAttribute('data-row-line'),
      )
    const labels = (kind: string) =>
      [...row('Loose').querySelectorAll(kind)].map((el) =>
        el.getAttribute('aria-label'),
      )

    const upper = () => row('Loose').querySelector('[data-row-line="top"]')
    /** A list where iii runs every chat names no harness. */
    const alone = (
      extra: Partial<Conversation> = {},
      more: Conversation[] = [],
    ) => [chat('Loose', extra), ...more]

    it('names its harness over the title, once and not below', () => {
      const conversations = [
        ...list,
        chat('Other', { harness: 'agent', earlierHarnesses: ['iii'] }),
      ]
      render({ grouping: 'recent' }, { conversations })
      expect(variant('Loose')).toBe('card')
      expect(upper()?.textContent).toMatch(/^iii/)
      expect(row('Loose').querySelectorAll('[data-logo]')).toHaveLength(1)
      expect(upper()?.querySelector('[data-logo]')).not.toBeNull()
      // What it ran on before stands behind it, as on every row.
      const other = row('Other').querySelector('[data-row-line="top"]')
      expect(other?.querySelector('[data-harness-name]')?.textContent).toBe(
        'Agent',
      )
      expect(
        other?.querySelector('[data-earlier-harness="iii"]'),
      ).not.toBeNull()
      // Said once: by the description, not by the words on the row.
      expect(row('Other').getAttribute('aria-description')).toBe(
        'on Agent, handed off from iii',
      )
      expect(
        other?.querySelector('[data-harness-name]')?.closest('[aria-hidden]'),
      ).not.toBeNull()
      expect(row('Webhooks').getAttribute('aria-description')).not.toContain(
        'on Agent',
      )
    })

    it('has the buttons, pin and unsent mark of every card', () => {
      localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["Loose"]')
      const conversations = [
        ...list.slice(0, 2),
        chat('Loose', { draftText: 'and then' }),
      ]
      render({ grouping: 'recent' }, { conversations, onDiscardDraft: vi.fn() })
      expect(
        upper()?.querySelector('[aria-label="Unsent draft"]'),
      ).not.toBeNull()
      expect(labels('button')).toEqual([
        'unpin Loose',
        'discard the draft of Loose',
        'archive Loose',
        'more actions for Loose',
      ])
    })

    it('names its model without one, the status beside that', () => {
      const conversations = alone({
        model: 'anthropic::claude-opus-5-6',
        status: 'working',
      })
      render({ grouping: 'recent' }, { conversations })
      expect(variant('Loose')).toBe('card')
      expect(lines()).toEqual(['top', 'middle'])
      expect(upper()?.querySelector('[data-model-name]')?.textContent).toMatch(
        /opus/i,
      )
      expect(upper()?.querySelector('[data-status="working"]')).not.toBeNull()
      expect(row('Loose').getAttribute('aria-description')).toMatch(
        /on .*opus/i,
      )
      // The title has its line to itself.
      const middle = row('Loose').querySelector('[data-row-line="middle"]')
      expect(middle?.textContent).toBe('Loose')
    })

    it('has a third line only for what there is', () => {
      const agent = chat('Digs', { parentId: 'Loose', status: 'working' })
      render({ grouping: 'recent' }, { conversations: alone({}, [agent]) })
      expect(lines()).toEqual(['top', 'middle', 'bottom'])
      expect(
        row('Loose').querySelector(
          '[data-row-line="bottom"] [aria-label="1 sub-agent running"]',
        ),
      ).not.toBeNull()
    })

    it('leaves a sub-agent the sign alone', () => {
      const agent = chat('Digs', { parentId: 'Loose', status: 'working' })
      render({ grouping: 'recent' }, { conversations: alone({}, [agent]) })
      const status = row('Digs').querySelector('[data-status="working"]')
      expect(status?.querySelector('.sr-only')?.textContent).toBe('Working')
    })

    it('says its status in words on one line too', () => {
      const conversations = alone({ status: 'working' })
      render({ grouping: 'recent', rows: 'compact' }, { conversations })
      const status = row('Loose').querySelector('[data-status]')
      expect(status?.querySelector('.sr-only')).toBeNull()
      expect(status?.textContent).toBe('Working')
    })
  })

  it('has the project’s own icon, and a folder where there is no project', () => {
    const mark = (title: string) =>
      row(title)
        .querySelector('[data-project-icon], [data-project-color]')
        ?.getAttribute('data-project-icon')
    const conversations = [
      chat('Hooks', { projectId: 'prj_acme' }),
      chat('Elsewhere', { workingDir: '/work/other' }),
    ]
    render({ grouping: 'recent' }, { conversations })
    expect(mark('Hooks')).toBe('letters')
    expect(mark('Elsewhere')).toBeUndefined()
    // The folder's mark, and nothing else, has this box.
    const boxes = [...row('Elsewhere').querySelectorAll('svg')].map((svg) =>
      svg.getAttribute('viewBox'),
    )
    expect(boxes).toContain('0 0 20 20')
    const icon = { kind: 'emoji', emoji: '🦊' } as const
    render(
      { grouping: 'recent' },
      { conversations, chatProjects: [{ ...acme, icon }] },
    )
    expect(mark('Hooks')).toBe('emoji')
  })

  it('has one line per chat when compact', () => {
    render({ grouping: 'recent', rows: 'compact' })
    expect(variant('Webhooks')).toBe('folder')
    expect(host.querySelector('[data-row-variant="card"]')).toBeNull()
    expect(row('Webhooks').textContent).toContain('Working')
    expect(JSON.parse(localStorage.getItem(VIEW_KEY) ?? '{}').rows).toBe(
      'compact',
    )
  })

  it('follows the layout this browser keeps, in the open list too', () => {
    render({ grouping: 'recent' })
    expect(row('Webhooks').textContent).toMatch(/^AWacme-webWorking/)
    act(() =>
      saveSidebarRowLayout(
        moveSidebarRowToken(
          DEFAULT_SIDEBAR_ROW_LAYOUT,
          'projectName',
          'hidden',
          0,
        ),
      ),
    )
    expect(row('Webhooks').textContent).toMatch(/^AWWorking/)
    act(() => saveSidebarRowLayout(DEFAULT_SIDEBAR_ROW_LAYOUT))
  })

  it('says that a chat waits for the person, whatever an agent does to the rows', () => {
    const named = ['project_icon', 'project_name', 'pull_request', 'issues']
    const items = [
      ...named,
      'time',
      'title',
      'harness',
      'sub_agents',
      ...Array(16).fill('spacer'),
    ].map((item) => ({ item, line: 'top' }))
    expect(items).toHaveLength(24)
    // Before the time where nothing says otherwise: here it stays in the middle.
    const change = parseAgentRowChange({
      id: 'worst',
      session_id: 'Webhooks',
      items: items.map((item, at) => ({ ...item, at })),
      reset: true,
    })
    if (!change) throw new Error('not read')
    const waiting = chat('Webhooks', {
      projectId: 'prj_acme',
      harness: 'agent',
      status: 'working',
      needsYou: 'approval',
    })
    render(
      { grouping: 'recent' },
      {
        conversations: [waiting],
        badgesOf: () => ({ pullRequests: <b>+53</b>, issues: <b>2256</b> }),
      },
    )
    act(() =>
      takeAgentRows(
        change.id,
        arrangeSidebarRows(readSidebarRowLayout(), change).layout,
      ),
    )
    expect(readSidebarRowLayout().top[4]?.id).toBe('time')
    expect(row('Webhooks').querySelectorAll('[data-row-line]')).toHaveLength(1)
    const status = row('Webhooks').querySelectorAll('[data-status]')
    expect(status).toHaveLength(1)
    expect(status[0].getAttribute('data-status')).toBe('approval')
    expect(status[0].closest('[data-row-time]')).not.toBeNull()
    // What is crowded out of the line is cut; the corner isn't part of that.
    expect(status[0].closest('.overflow-x-clip')).toBeNull()
    expect(row('Webhooks').querySelector('[data-row-title]')?.textContent).toBe(
      'Webhooks',
    )
    act(() => undoAgentRows())
  })

  it('draws the badges of what a chat is linked to', () => {
    const badgesOf = (c: Conversation) =>
      c.id === 'Loose' ? { pullRequests: <b>+53</b> } : undefined
    render({ grouping: 'recent' }, { badgesOf })
    expect(row('Loose').textContent).toContain('+53')
    expect(row('Webhooks').textContent).not.toContain('+53')
  })

  const linked = (number: number, kind = 'pull_request') => ({
    id: `${kind}:github.com/acme/shop#${number}`,
    kind,
    key: String(number),
    label: `#${number}`,
    url: `https://github.com/acme/shop/pull/${number}`,
    state: { category: 'open' },
  })

  it('has room for the issues only on one line, as T3 Code', () => {
    const items = [linked(7), linked(41, 'issue')]
    const conversations = [
      chat('One', { sessionMetadata: { linked_items: items } }),
    ]
    render(
      { grouping: 'recent', rows: 'compact' },
      { conversations, badgesOf: conversationBadges },
    )
    const badges = [...row('One').querySelectorAll('[data-linked-badge]')]
    expect(badges.map((badge) => badge.textContent)).toEqual(['41'])
  })

  it('opens the item of a badge, not the chat, and says it in the row', () => {
    const onSelect = vi.fn()
    const conversations = [
      chat('One', { sessionMetadata: { linked_items: [linked(7)] } }),
      chat('Two', {
        sessionMetadata: { linked_items: [linked(8), linked(9)] },
      }),
      chat('Child', {
        parentId: 'One',
        status: 'working',
        sessionMetadata: {},
      }),
    ]
    render(
      { grouping: 'recent' },
      { conversations, badgesOf: conversationBadges, onSelect },
    )
    const badge = (id: string) =>
      row(id).querySelector('[data-linked-badge]') as HTMLElement
    expect(badge('One').getAttribute('href')).toBe(
      'https://github.com/acme/shop/pull/7',
    )
    // jsdom has no page to go to.
    badge('One').addEventListener('click', (event) => event.preventDefault())
    act(() => badge('One').click())
    act(() => badge('Two').click())
    expect(onSelect).not.toHaveBeenCalled()
    expect(document.querySelectorAll('[data-linked-item]')).toHaveLength(2)
    expect(badge('Child')).toBeNull()
    expect(row('One').getAttribute('aria-description')).toContain('PR #7, open')
  })

  it('hands keyboard focus to Undo after pinning and unpinning', async () => {
    vi.useFakeTimers()
    try {
      render({ grouping: 'recent' })
      for (const action of ['pin', 'unpin']) {
        const button = row('Loose').querySelector<HTMLElement>(
          `[aria-label="${action} Loose"]`,
        )
        expect(button).not.toBeNull()
        act(() => {
          button?.focus()
          button?.click()
        })
        await act(async () => void (await vi.advanceTimersByTimeAsync(50)))
        expect(document.activeElement?.textContent).toBe('Undo')
      }
    } finally {
      act(() => (document.activeElement as HTMLElement).blur())
      act(() => void vi.advanceTimersByTime(6000))
      vi.useRealTimers()
    }
  })

  it('lets a failure rest once it was looked at', () => {
    const failed = [chat('Broken', { status: 'error', statusReason: 'no' })]
    render({ grouping: 'recent' }, { conversations: failed })
    expect(row('Broken').textContent).toContain('Failed')
    render(
      { grouping: 'recent' },
      { conversations: failed, seenFailures: new Set(['Broken']) },
    )
    expect(row('Broken').textContent).not.toContain('Failed')
    expect(row('Broken').getAttribute('aria-description')).toBe('on iii')
  })

  it('marks unsent text on a chat, not on the open one, and discards it', () => {
    const onDiscardDraft = vi.fn()
    const onSelect = vi.fn()
    const conversations = [
      chat('Written', {
        projectId: 'prj_acme',
        draftText: 'and then rename it',
      }),
      chat('Open', { draftText: 'still typing' }),
    ]
    render(
      { grouping: 'recent' },
      { conversations, activeId: 'Open', onDiscardDraft, onSelect },
    )
    const mark = '[aria-label="Unsent draft"]'
    expect(row('Written').querySelector(mark)).not.toBeNull()
    expect(row('Open').querySelector(mark)).toBeNull()
    const discard = row('Written').querySelector(
      '[aria-label="discard the draft of Written"]',
    ) as HTMLElement
    act(() => discard.click())
    expect(onDiscardDraft.mock.calls).toEqual([['Written', true]])
    expect(onSelect).not.toHaveBeenCalled()
  })

  it('draws a chat that was never sent as a draft, before the others', () => {
    const conversations = [
      ...list,
      chat('new', {
        draft: true,
        draftText: 'Fix the build',
        workingDir: '/home/u/acme/web',
      }),
    ]
    const draft = () =>
      host.querySelector('[data-unsent-chat="new"]') as HTMLElement
    render({ grouping: 'recent' }, { conversations })
    expect(draft().textContent).toBe('AWacme-webFix the build')
    expect(draft().getAttribute('data-row-variant')).toBe('card')
    expect(draft().compareDocumentPosition(row('Loose'))).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    )
  })

  it('names a harness used only by a draft', () => {
    const draft = chat('new', {
      draft: true,
      draftText: 'Fix the build',
      harness: 'agent',
    })
    render({ grouping: 'recent' }, { conversations: [chat('Loose'), draft] })
    const row = host.querySelector('[data-unsent-chat="new"]')
    // Its initial stands for the logo it has none of.
    expect(row?.textContent).toBe('AAgentFix the build')
    expect(row?.getAttribute('aria-description')).toBe('Not sent · Agent')
  })

  it('names the harness of one that has no project, else its model', () => {
    const unsent = chat('new', { draft: true, draftText: 'Fix the build' })
    const draft = () =>
      host.querySelector<HTMLElement>('[data-unsent-chat="new"]')
    render({ grouping: 'recent' }, { conversations: [...list, unsent] })
    expect(draft()?.getAttribute('data-row-variant')).toBe('card')
    expect(draft()?.textContent).toBe('iiiFix the build')
    expect(draft()?.querySelector('[data-logo]')).not.toBeNull()
    expect(draft()?.getAttribute('aria-description')).toBe('Not sent · iii')
    const alone = { ...unsent, model: 'anthropic::claude-opus-5-6' }
    render({ grouping: 'recent' }, { conversations: [alone] })
    expect(draft()?.textContent).toMatch(/opus.*Fix the build$/i)
    expect(draft()?.getAttribute('data-row-variant')).toBe('card')
    expect(draft()?.style.getPropertyValue('--sidebar-card-height')).toBe(
      '3.75rem',
    )
  })

  it('hands a dropped file to the chat it was dropped on', () => {
    const onDropFiles = vi.fn()
    render({ grouping: 'recent' }, { onDropFiles })
    const file = new File(['x'], 'notes.txt')
    const drop = (title: string) => {
      const event = new Event('drop', { bubbles: true, cancelable: true })
      Object.assign(event, {
        dataTransfer: { types: ['Files'], files: [file] },
      })
      act(() => {
        row(title).dispatchEvent(event)
      })
    }
    drop('Research')
    drop('Loose')
    expect(onDropFiles.mock.calls).toEqual([['Loose', [file]]])
  })

  it('lets no file dropped beside a row reach the browser', () => {
    const onDropFiles = vi.fn()
    render({ grouping: 'project' }, { onDropFiles })
    const send = (type: string, target: Element, types = ['Files']) => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      const dataTransfer = { types, files: [], dropEffect: 'copy' }
      Object.assign(event, { dataTransfer })
      act(() => void target.dispatchEvent(event))
      return {
        taken: event.defaultPrevented,
        dropEffect: dataTransfer.dropEffect,
      }
    }
    const beside = [
      host.querySelector('.conversation-list-scroll'),
      host.querySelector('[data-chat-project]'),
      host.querySelector('nav'),
      row('Research'),
    ] as Element[]
    for (const target of beside) {
      expect(send('dragover', target)).toMatchObject({
        taken: true,
        dropEffect: 'none',
      })
      expect(send('drop', target).taken).toBe(true)
      // Text and links are the browser's own business.
      expect(send('dragover', target, ['text/plain']).taken).toBe(false)
    }
    expect(send('dragover', row('Loose')).dropEffect).toBe('copy')
    expect(onDropFiles).not.toHaveBeenCalled()
  })
})
