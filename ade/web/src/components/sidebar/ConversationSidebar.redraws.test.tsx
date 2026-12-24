// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'

type RowProps = ComponentProps<
  typeof import('./ConversationRow')['ConversationRow']
>
/** The rows drawn, in order, and what each was last given. */
const { drawn, given } = vi.hoisted(() => ({
  drawn: [] as string[],
  given: new Map<string, RowProps>(),
}))
vi.mock('./ConversationRow', async (original) => {
  const actual = await original<typeof import('./ConversationRow')>()
  return {
    ...actual,
    ConversationRow: (props: RowProps) => {
      drawn.push(props.conversation.id)
      given.set(props.conversation.id, props)
      return <actual.ConversationRow {...props} />
    },
  }
})

import { ConversationSidebar } from './ConversationSidebar'

const project: ChatProject = {
  id: 'garden',
  name: 'Garden',
  color: 'teal',
  folders: ['/work/garden'],
  created_at_ms: 0,
  updated_at_ms: 0,
}
const chat = (
  id: string,
  updatedAt: number,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt,
  ...extra,
})
const word = (of: Conversation, content: string): Conversation => ({
  ...of,
  messages: [{ id: 'live', role: 'assistant', content, createdAt: 1 }],
  updatedAt: of.updatedAt + 1,
})

const handlers = {
  onSelect: vi.fn(),
  onRename: vi.fn(),
  onRemove: vi.fn(),
  onSaveDetails: vi.fn(async () => {}),
  onMoveToProject: vi.fn(async () => {}),
}
let host: HTMLDivElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener() {},
    removeEventListener() {},
  }))
  localStorage.clear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  given.clear()
  vi.unstubAllGlobals()
})
const show = (conversations: Conversation[], projects?: ChatProject[]) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          activeId="a"
          chatProjects={projects}
          {...handlers}
        />
      </TooltipProvider>,
    ),
  )

describe('a reply being written in one chat', () => {
  it.each([
    ['by date', undefined],
    ['in a project, where rows can be moved', [project]],
  ])('draws only its row, %s', (_, projects) => {
    const own = projects && { projectId: project.id }
    const live = chat('a', 30, own)
    const rest = [chat('b', 20, own), chat('c', 10, own)]
    show([live, ...rest], projects)
    expect(new Set(drawn)).toEqual(new Set(['a', 'b', 'c']))
    drawn.length = 0
    show([word(live, 'One'), ...rest], projects)
    show([word(live, 'One two'), ...rest], projects)
    expect(drawn).toEqual(['a', 'a'])
  })

  it("draws a sub-agent's row, which looks up its parent", () => {
    const live = chat('a', 30)
    const child = chat('child', 20, { parentId: 'a', status: 'working' })
    show([live, child, chat('b', 10)])
    drawn.length = 0
    show([word(live, 'One'), child, chat('b', 10)])
    expect(drawn).not.toContain('b')
    expect(given.get('child')?.conversations?.map((c) => c.id)).toContain('a')
  })

  it('gives a kept side chat the list too, for its Details', () => {
    const kept = chat('kept', 20, {
      sessionMetadata: { side_chat_of: 'a', side_chat_keep: true },
    })
    show([chat('a', 30), kept, chat('b', 10)])
    expect(given.get('kept')?.conversations?.map((c) => c.id)).toContain('a')
    expect(given.get('b')?.conversations).toBeUndefined()
  })
})

it('a kept row still acts on its own chat', () => {
  const live = chat('a', 30)
  const other = chat('b', 20)
  show([live, other])
  show([word(live, 'One'), other])
  const row = given.get('b')
  row?.onSelect()
  row?.onRename('New name')
  row?.onSaveDetails?.({ title: 'x' } as never)
  row?.onRemove()
  expect(handlers.onSelect).toHaveBeenCalledExactlyOnceWith('b')
  expect(handlers.onRename).toHaveBeenCalledExactlyOnceWith('b', 'New name')
  expect(handlers.onSaveDetails).toHaveBeenCalledExactlyOnceWith('b', {
    title: 'x',
  })
  expect(handlers.onRemove).toHaveBeenCalledExactlyOnceWith('b')
})

it('archiving takes a chat out of Pinned that was pinned after its row was drawn', () => {
  const chats = [chat('a', 30), chat('b', 20)]
  show(chats)
  const early = given.get('b')
  act(() => early?.onTogglePin?.())
  expect(given.get('b')?.pinned).toBe(true)
  act(() => early?.onToggleArchive?.())
  const pins = localStorage.getItem('iii-chat-pinned') ?? ''
  expect(pins).not.toContain('"b"')
})
