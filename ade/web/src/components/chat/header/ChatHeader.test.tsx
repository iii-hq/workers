// @vitest-environment jsdom
import { act, type ComponentProps, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { markDisplayed } from '@/lib/chat-aside'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import { mentionDeleted } from '@/lib/mentions/views'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  conversations: [] as unknown[],
  pages: [] as { id: string }[],
  openPanel: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: () => ({
    backend: { id: 'mock' },
    conversations: mocks.conversations,
    saveDetails: vi.fn(),
    moveToProject: vi.fn(),
  }),
}))
vi.mock('@/lib/ui-slots', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useExtPages: () => mocks.pages,
}))
vi.mock('@/lib/panel-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  requestPanelOpen: mocks.openPanel,
}))

import { ChatHeader } from './ChatHeader'

const chat = (over: Partial<Conversation> = {}): Conversation => ({
  id: 'here',
  title: 'Fix login bug',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...over,
})

const publish = (...chats: { id: string; title: string }[]) =>
  publishLiveMentionViews('session', chatMentionViews(chats))

let root: Root
let host: HTMLDivElement
const onRename = vi.fn()
const onOpenDetails = vi.fn()

async function show(
  conversation: Conversation,
  props: Partial<ComponentProps<typeof ChatHeader>> = {},
) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatHeader
          conversation={conversation}
          title={conversation.title}
          project={null}
          onOpenDetails={onOpenDetails}
          onRename={onRename}
          titleRef={createRef()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
}

const parent = () => host.querySelector<HTMLElement>('[data-origin-crumb]')
const title = () => host.querySelector<HTMLElement>('[data-chat-title]')
const badge = () => host.querySelector<HTMLElement>('[data-header-badge]')
const field = () =>
  host.querySelector<HTMLInputElement>('input[aria-label="Chat title"]')
const menuRows = () =>
  [...document.body.querySelectorAll('[role="menuitem"]')].map(
    (row) => row.textContent,
  )
const click = (el: Element | null, detail = 1) =>
  act(async () => {
    el?.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, detail }),
    )
  })
const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 30))
  })
const press = (key: string) =>
  act(async () => {
    field()?.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })
async function startRename() {
  await click(title())
  await click(title(), 2)
  await act(async () => {
    title()?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
  })
  await settle()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.conversations = []
  mocks.pages = []
  mocks.openPanel.mockReset()
  onRename.mockReset()
  onOpenDetails.mockReset()
  localStorage.clear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  publish()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

// Prevents: a parent that keeps the title it had when the chat began, or a
// crumb that opens nothing.
it('names the parent as it is called now, and opens it', async () => {
  const opened = vi.fn()
  const off = setMentionSessionOpener(opened)
  publish({ id: 'p', title: 'Plan the release' })
  await show(chat({ parentId: 'p' }))
  expect(parent()?.getAttribute('aria-label')).toBe(
    'Open parent chat: Plan the release',
  )
  await act(async () => publish({ id: 'p', title: 'Release 2' }))
  expect(parent()?.textContent).toBe('Release 2')
  await click(parent())
  expect(opened).toHaveBeenCalledWith('p')
  off()
})

// Prevents: a button to a chat that is gone, and an unnamed crumb.
it('keeps a deleted parent’s last title without a button', async () => {
  publish({ id: 'gone', title: 'Old plan' })
  await show(chat({ forkedFrom: 'gone' }))
  expect(parent()?.tagName).toBe('BUTTON')
  await act(async () => {
    mentionDeleted('session', 'gone')
    publish()
  })
  expect(parent()?.tagName).toBe('SPAN')
  expect(parent()?.textContent).toBe('Old plan (deleted)')

  await show(chat({ forkedFrom: 'never-read' }))
  expect(parent()).toBeNull()
})

// Prevents: a side pane that names the chat standing right beside it.
it('leaves the parent out of a side pane beside it', async () => {
  publish({ id: 'p', title: 'Plan' })
  let release = () => {}
  await act(async () => {
    release = markDisplayed('p')
  })
  await show(chat({ parentId: 'p' }), { sidePane: true })
  expect(parent()).toBeNull()
  await act(async () => release())
  expect(parent()?.textContent).toBe('Plan')
})

// Prevents: "Conversation details", which a click on the title used to open,
// getting lost with that click.
it('opens the chat’s menu on a click, with its details in it', async () => {
  await show(chat(), { onRemove: vi.fn() })
  await click(title())
  await settle()
  expect(menuRows()).toEqual([
    'Conversation details',
    'Pin',
    'Archive',
    'Delete',
  ])
  const details = document.body.querySelector('[role="menuitem"]')
  await click(details)
  expect(onOpenDetails).toHaveBeenCalled()
})

// Prevents: a pin that the list never shows, as the project is archived.
it('pins nothing in an archived project, a sub-agent there included', async () => {
  localStorage.setItem(
    CHAT_LIST_ARRANGEMENT_KEY,
    JSON.stringify({ archivedGroups: ['project:/w/app'] }),
  )
  const parentChat = chat({ id: 'p', workingDir: '/w/app' })
  mocks.conversations = [parentChat]
  const pin = () =>
    [...document.body.querySelectorAll('[role="menuitem"]')].find(
      (row) => row.textContent === 'Pin',
    )
  for (const [shown, off] of [
    [chat({ workingDir: '/w/app' }), true],
    [chat({ parentId: 'p', workingDir: '/w/other' }), true],
    [chat({ workingDir: '/w/other' }), false],
  ] as const) {
    await show(shown)
    await click(title())
    await settle()
    expect(pin()?.getAttribute('aria-disabled') === 'true').toBe(off)
    await click(title())
    await settle()
  }
})

// Prevents: a double click that leaves the menu open over the field, a name
// that Escape saves, and a focus that is lost with the field.
it('renames in place on a double click', async () => {
  await show(chat())
  await startRename()
  expect(menuRows()).toEqual([])
  expect(document.activeElement).toBe(field())
  const input = field()
  if (input) input.value = 'Dropped'
  await press('Escape')
  expect(field()).toBeNull()
  expect(onRename).not.toHaveBeenCalled()
  expect(document.activeElement).toBe(title())

  await startRename()
  const again = field()
  if (again) again.value = '  Fix signup bug '
  await press('Enter')
  expect(onRename).toHaveBeenCalledExactlyOnceWith('Fix signup bug')
  expect(document.activeElement).toBe(title())

  await startRename()
  const empty = field()
  if (empty) empty.value = '  '
  await press('Enter')
  expect(onRename).toHaveBeenCalledTimes(1)
})

// Prevents: a rename where the chat only reads.
it('does not rename without a way to save it', async () => {
  await show(chat(), { onRename: undefined })
  await startRename()
  expect(field()).toBeNull()
})

const started_by = {
  kind: 'schedule',
  worker: 'cron',
  name: 'Morning check',
  id: 'a1',
}

// Prevents: a badge that looks clickable where no schedules page is, and one
// on a fork, which only copied the record.
it('says which schedule started the chat, and opens it where it can', async () => {
  await show(chat({ sessionMetadata: { started_by } }))
  expect(badge()?.textContent).toBe('From Morning check')
  expect(badge()?.tagName).toBe('SPAN')

  mocks.pages = [{ id: 'cron' }]
  await show(chat({ sessionMetadata: { started_by } }))
  await click(badge())
  expect(mocks.openPanel).toHaveBeenCalledWith({
    pageId: 'cron',
    context: { action: 'saved', id: 'a1' },
  })
  // Prevents: no way to the schedule in a narrow pane, which hides the badge.
  await click(title())
  await settle()
  expect(menuRows()).toContain('Open schedule')
  await click(title())

  await show(chat({ forkedFrom: 'x', sessionMetadata: { started_by } }))
  expect(badge()).toBeNull()
})
