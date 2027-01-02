// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({ call: vi.fn(), off: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'b',
    call: mocks.call,
    on: () => mocks.off,
    observe: () => mocks.off,
    addConnectionStateListener: (handler: (state: string) => void) => {
      handler('connected')
      return mocks.off
    },
  }),
}))

import { useConversationsWithLinkReadings } from './use-link-readings'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  sessionMetadata: { linked_items: [{ id: 'i', kind: 'issue', key: '1' }] },
  ...extra,
})
const list = [
  chat('linked'),
  chat('sub-agent', { parentId: 'linked' }),
  chat('bare', { sessionMetadata: {} }),
]

let root: Root
let shown: Conversation[]
let filed: Conversation[]
let beside: Conversation[]
const NONE: Conversation[] = []
function List({
  enabled,
  chats,
  archived = NONE,
}: {
  enabled: boolean
  chats: Conversation[]
  archived?: Conversation[]
}) {
  const both = useConversationsWithLinkReadings(chats, archived, enabled)
  shown = both.listed
  filed = both.archived
  return null
}
function Beside({ chats }: { chats: Conversation[] }) {
  beside = useConversationsWithLinkReadings(chats, NONE, true).listed
  return null
}
const render = (enabled = true) =>
  act(async () => root.render(<List enabled={enabled} chats={list} />))
const can = (linkStandings: boolean, links = linkStandings) =>
  act(async () =>
    setChatCapabilitiesForTests({
      ...NO_CHAT_CAPABILITIES,
      loaded: true,
      links,
      linkStandings,
    }),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.off.mockClear()
  mocks.call.mockReset().mockResolvedValue({
    sessions: [
      {
        session_id: 'linked',
        items: [{ id: 'i', state: { category: 'merged' } }],
      },
    ],
  })
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

it('asks nothing of a harness that cannot say, nor while the list is away', async () => {
  await can(false)
  await render()
  expect(shown).toBe(list)
  await can(true)
  await render(false)
  mocks.call.mockClear()
  await render(false)
  expect(mocks.call).not.toHaveBeenCalled()
})

it('joins what it reads onto the chats with links, and keeps it while the harness is away', async () => {
  await can(true)
  await render()
  expect(mocks.call.mock.calls.map(([id, payload]) => [id, payload])).toEqual([
    ['harness::links::standing', { session_ids: ['linked'] }],
  ])
  const state = () => shown[0].linkReadings?.[0].state?.category
  expect(state()).toBe('merged')
  expect(shown.slice(1)).toEqual(list.slice(1))
  await can(false)
  expect(state()).toBe('merged')
  await can(true)
  expect(mocks.call).toHaveBeenCalledTimes(2)
  await render(false)
  expect(mocks.off).toHaveBeenCalledTimes(3)
  expect(state()).toBe('merged')
})

it('says it of an archived chat too, and reads both lists at once', async () => {
  await can(true)
  const archived = [chat('filed')]
  mocks.call.mockResolvedValue({
    sessions: [
      {
        session_id: 'filed',
        items: [{ id: 'i', state: { category: 'merged' } }],
      },
    ],
  })
  await act(async () =>
    root.render(<List enabled chats={list} archived={archived} />),
  )
  expect(mocks.call.mock.calls.map(([, payload]) => payload)).toEqual([
    { session_ids: ['linked', 'filed'] },
  ])
  expect(filed[0].linkReadings?.[0].state?.category).toBe('merged')
  expect(shown[0].linkReadings).toBeUndefined()
})

it('forgets what it read when a harness is back that cannot say', async () => {
  await can(true)
  await render()
  expect(shown[0].linkReadings).toBeDefined()
  await can(false, true)
  expect(shown).toBe(list)
  expect(mocks.off).toHaveBeenCalledTimes(3)
})

it('leaves the chats alone in two lists beside each other', async () => {
  await can(true)
  const both = (chats: Conversation[]) =>
    act(async () =>
      root.render(
        <>
          <List enabled chats={chats} />
          <Beside chats={chats} />
        </>,
      ),
    )
  await both(list)
  const before = [shown[0], beside[0]]
  expect(before.map((c) => c.linkReadings)).not.toContain(undefined)
  // A word of a reply: the list is new, the chat with links is not.
  await both([...list])
  expect(shown[0]).toBe(before[0])
  expect(beside[0]).toBe(before[1])
})
