// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { BUILT_IN_HARNESS, setHarnessCatalogForTests } from '@/lib/harnesses'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
} from '@/lib/sidebar-row-layout'
import { saveSidebarRowLayout } from '@/lib/sidebar-row-layout-store'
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
    expect(variant('Webhooks')).toBe('folder-multiline')
    expect(row('Webhooks').textContent).not.toContain('acme-web')
    // No project's header names none.
    expect(variant('Loose')).toBe('card')
  })

  it('has one line per chat when compact, the status still in words', () => {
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
    expect(row('Webhooks').textContent).toMatch(/^acme-webWorking/)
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
    expect(row('Webhooks').textContent).toMatch(/^Working/)
    act(() => saveSidebarRowLayout(DEFAULT_SIDEBAR_ROW_LAYOUT))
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

  it('lets a failure rest once it was looked at', () => {
    const failed = [chat('Broken', { status: 'error', statusReason: 'no' })]
    render({ grouping: 'recent' }, { conversations: failed })
    expect(row('Broken').textContent).toContain('Failed')
    render(
      { grouping: 'recent' },
      { conversations: failed, seenFailures: new Set(['Broken']) },
    )
    expect(row('Broken').textContent).not.toContain('Failed')
    expect(row('Broken').hasAttribute('aria-description')).toBe(false)
  })

  it('marks unsent text on a chat, not on the open one, and discards it', () => {
    const onDiscardDraft = vi.fn()
    const onSelect = vi.fn()
    const conversations = [
      chat('Written', { draftText: 'and then rename it' }),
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
    expect(draft().textContent).toBe('acme-webFix the build')
    expect(draft().getAttribute('data-row-variant')).toBe('card')
    expect(draft().compareDocumentPosition(row('Loose'))).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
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
