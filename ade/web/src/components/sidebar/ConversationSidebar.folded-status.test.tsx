// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

const project = (id: string): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders: [`/work/${id}`],
  created_at_ms: 0,
  updated_at_ms: 0,
})
let age = 100
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: age--,
  projectId: 'acme',
  ...extra,
})
const three = [chat('one'), chat('two'), chat('three')]
const failed = { status: 'error', statusReason: 'boom' } as const

const list = (
  conversations: Conversation[],
  props: Partial<Parameters<typeof ConversationSidebar>[0]> = {},
) => (
  <TooltipProvider>
    <ConversationSidebar
      conversations={conversations}
      activeId={null}
      onSelect={vi.fn()}
      onRename={vi.fn()}
      onRemove={vi.fn()}
      chatProjects={[project('acme')]}
      {...props}
    />
  </TooltipProvider>
)
const html = (...of: Parameters<typeof list>) =>
  renderToStaticMarkup(list(...of))

/** What the headings and "N more" say, in the list's order. */
function said(...of: Parameters<typeof html>) {
  const box = document.createElement('div')
  box.innerHTML = html(...of)
  return saidIn(box)
}
function saidIn(box: HTMLElement) {
  return [...box.querySelectorAll('[data-heading-status]')].map((status) => [
    status.closest('button, [role="button"]')?.textContent,
    status.textContent,
  ])
}
const fold = (...keys: string[]) =>
  localStorage.setItem('iii-chat-groups-collapsed', JSON.stringify(keys))

afterEach(() => {
  localStorage.clear()
  vi.unstubAllGlobals()
})

describe('a folded heading', () => {
  it('says the most urgent status inside, and nothing when open', () => {
    const chats = [
      chat('a', { status: 'working' }),
      chat('b', failed),
      chat('c', { needsYou: 'approval' }),
    ]
    expect(said(chats)).toEqual([])
    fold('chat-project:acme')
    expect(said(chats)).toEqual([['AEacmeApproval', 'Approval']])
    expect(said(chats.slice(0, 2))).toEqual([['AEacmeFailed', 'Failed']])
    expect(said(chats.slice(0, 1))[0][1]).toContain('Working')
    expect(said(three)).toEqual([])
  })

  it('leaves the word to the tooltip where a name and buttons need the room', () => {
    fold('chat-project:acme', 'recent:today')
    const now = { projectId: undefined, updatedAt: Date.now() }
    const box = document.createElement('div')
    box.innerHTML = html([
      chat('a', { needsYou: 'approval' }),
      chat('b', { ...now, needsYou: 'approval' }),
    ])
    const [project, ...others] = [
      ...box.querySelectorAll('[data-heading-status] [data-status]'),
    ]
    expect(project.getAttribute('title')).toBe('Approval')
    expect(project.querySelector('.sr-only')?.textContent).toBe('Approval')
    expect(others).toEqual([])
    localStorage.setItem('iii-chat-grouping', 'date')
    box.innerHTML = html([chat('b', { ...now, needsYou: 'approval' })], {
      chatProjects: undefined,
    })
    const day = box.querySelector('[data-heading-status] [data-status]')
    expect(day?.textContent).toBe('Approval')
    expect(day?.querySelector('.sr-only')).toBeNull()
  })

  it.each([
    ['a project', {}, 'chat-project:acme', '[data-chat-project] button'],
    [
      'a folder',
      { projectId: undefined, workingDir: '/work/shop' },
      'project:/work/shop',
      '.conversation-project-header button',
    ],
    [
      'a group',
      { chatGroup: { id: 'g', name: 'Trip', position: 1, revision: 1 } },
      'chat-group:g',
      '[data-chat-group-header] button',
    ],
  ])('says the word in the card of %s', async (_, extra, key, heading) => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    fold(key)
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], grouping: 'project' }),
    )
    const box = document.createElement('div')
    document.body.append(box)
    const root = createRoot(box)
    const waits = chat('a', { needsYou: 'approval', ...extra })
    const props = key.startsWith('project:') ? { chatProjects: undefined } : {}
    act(() => root.render(list([waits], props)))
    await act(async () => {
      box.querySelector<HTMLElement>(heading)?.focus()
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    const status = document.querySelector('[data-folder-card-status]')
    expect(status?.textContent).toBe('Approval')
    expect(status?.querySelector('.sr-only')).toBeNull()
    act(() => root.unmount())
    box.remove()
  })

  it('knows of a sub-agent that is not loaded', () => {
    fold('chat-project:acme')
    const [first, ...others] = three
    const asks = (asksBelow: number) =>
      said([{ ...first, asksBelow }, ...others]).map(([, status]) => status)
    expect(asks(Number.POSITIVE_INFINITY)).toEqual(['Approval'])
    expect(asks(1_700_000_000_000)).toEqual(['Input'])
    expect(asks(0)).toEqual([])
  })

  it('says for an archived project only that somebody waits', () => {
    localStorage.setItem(
      'iii-chat-arrangement',
      JSON.stringify({ archivedGroups: ['chat-project:acme'] }),
    )
    const asks = [chat('a', { needsYou: 'approval' })]
    const archive = {
      available: true,
      chats: [],
      below: [],
      hasMore: false,
      loading: false,
      failed: false,
      load: () => {},
      set: async () => null,
      bringBack: async () => [],
    }
    // Mounted: only then is what this browser keeps read anew.
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const box = document.createElement('div')
    const show = (conversations: Conversation[]) => {
      const root = createRoot(box)
      act(() => root.render(list(conversations, { archive })))
      const shown = { text: box.textContent, says: saidIn(box) }
      act(() => root.unmount())
      return shown
    }
    // Folded, the section counts it, though only this browser filed the project.
    expect(show(asks).text).toContain('1 waits for you')
    expect(show(asks).says).toEqual([])
    fold('open:archived')
    expect(show(asks).says).toEqual([['AEacmeApproval', 'Approval']])
    const works = [chat('a', { status: 'working' })]
    expect(show(works).says).toEqual([])
  })

  it('counts a sub-agent, and no failure that was looked at', () => {
    fold('chat-project:acme')
    const child = chat('child', {
      parentId: 'one',
      hierarchyResolved: true,
      needsYou: 'input',
    })
    expect(said([...three, child])[0][1]).toBe('Input')
    const chats = [...three, chat('old', failed)]
    expect(said(chats, { seenFailures: new Set(['old']) })).toEqual([])
  })

  it('does so for a day and for a folder too', () => {
    const here = chat('a', {
      projectId: undefined,
      updatedAt: Date.now(),
      workingDir: '/work/shop',
      needsYou: 'approval',
    })
    const without = { chatProjects: undefined }
    fold('recent:today', 'project:/work/shop')
    expect(said([here], without)).toEqual([['TodayApproval', 'Approval']])
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], grouping: 'project' }),
    )
    expect(said([here], without)).toEqual([['shop1Approval', 'Approval']])
  })
})

describe('"N more"', () => {
  it('speaks for the chats it hides, not for those in sight', () => {
    const fourth = chat('four', { needsYou: 'approval' })
    const fifth = chat('five')
    expect(said([...three, fourth])).toEqual([])
    expect(said([...three, fourth, fifth])).toEqual([
      ['2 moreApproval', 'Approval'],
    ])
    const [first, ...others] = three
    expect(
      said([
        { ...first, needsYou: 'approval' },
        ...others,
        chat('four'),
        fifth,
      ]),
    ).toEqual([])
    // Opened, it stands in the list and speaks for itself.
    expect(said([...three, fourth, fifth], { activeId: 'four' })).toEqual([])
  })
})
