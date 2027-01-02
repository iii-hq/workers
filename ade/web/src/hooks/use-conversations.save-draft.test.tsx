// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  listSessions,
  type SetDraftResponse,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

/** A Stop saves the draft before it takes a message out of the queue. */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root
let change: (state: string) => void
const session = {
  session_id: 's-1',
  title: 'Chat',
  status: 'idle',
  created_at: 1,
  updated_at: 2,
  metadata: {},
} as unknown as SessionMeta

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async () => null,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: (listener: (state: string) => void) => {
      change = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([session])
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionDraft)
    .mockReset()
    .mockResolvedValue({} as never)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
  await act(async () => vi.advanceTimersByTimeAsync(0))
  expect(api.conversations.map((c) => c.id)).toContain('s-1')
})

afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('saves what the draft is about to become at once', async () => {
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    await api.saveDraftNow('s-1', { text: 'And the plums', attachments: [] })
  })
  expect(setSessionDraft).toHaveBeenCalledExactlyOnceWith(
    's-1',
    'And the plums',
    [],
  )
  // The composer shows it only when the message is out of the queue.
  expect(api.getDraftText('s-1')).toBe('And the pears')
})

it('saves a file where it is about to stand, and is through when one is gone', async () => {
  const file = (id: string, offset: number) => ({
    id,
    attachmentId: id,
    name: `${id}.txt`,
    type: 'text/plain',
    size: 1,
    offset,
  })
  vi.mocked(setSessionDraft).mockImplementation(async (_id, draft, ids) => {
    if (ids?.includes('gone'))
      throw new Error('session/invalid_request: unknown attachment gone; …')
    const attachments = ids?.map((attachment_id) => ({ attachment_id })) ?? []
    return { draft, attachments } as SetDraftResponse
  })
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    const next = {
      text: 'See  first\n\nAnd the pears',
      attachments: [file('plan', 4), file('gone', 10)],
    }
    expect(await api.saveDraftNow('s-1', next)).toBe(true)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith(
    's-1',
    'See @attachment(id="plan") first\n\nAnd the pears',
    ['plan'],
  )
  expect(api.getDraftAttachments('s-1')).toBeUndefined()
})

it('says whether it is saved, and saves again when it was not', async () => {
  vi.mocked(setSessionDraft).mockRejectedValueOnce(new Error('gone'))
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    expect(await api.saveDraftNow('s-1')).toBe(false)
    expect(await api.saveDraftNow('s-1')).toBe(true)
    expect(await api.saveDraftNow('s-1')).toBe(true)
  })
  expect(vi.mocked(setSessionDraft).mock.calls).toEqual([
    ['s-1', 'And the pears', []],
    ['s-1', 'And the pears', []],
  ])
})

it('a save that is still out does not make the next one needless', async () => {
  let answer = () => {}
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    await api.saveDraftNow('s-1')
  })
  vi.mocked(setSessionDraft).mockImplementationOnce(
    () => new Promise((resolve) => (answer = () => resolve({} as never))),
  )
  await act(async () => {
    void api.saveDraftNow('s-1', { text: 'And the plums', attachments: [] })
    const saved = api.saveDraftNow('s-1')
    await vi.waitFor(() => expect(setSessionDraft).toHaveBeenCalledTimes(2))
    answer()
    expect(await saved).toBe(true)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'And the pears', [])
})

it('a save whose answer was lost counts as not known', async () => {
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    await api.saveDraftNow('s-1')
    // It was written, and only its answer did not come.
    vi.mocked(setSessionDraft).mockRejectedValueOnce(new Error('timed out'))
    await api.saveDraftNow('s-1', { text: 'And the plums', attachments: [] })
    await api.saveDraftNow('s-1')
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'And the pears', [])
})

it('what the draft is about to become does not come back as the draft', async () => {
  await act(async () => {
    await api.saveDraftNow('s-1', { text: 'And the plums', attachments: [] })
  })
  vi.mocked(listSessions).mockResolvedValue([
    { ...session, draft: 'And the plums' },
  ])
  await act(async () => {
    change('disconnected')
    change('connected')
    await vi.advanceTimersByTimeAsync(5_000)
  })
  const row = api.conversations.find((c) => c.id === 's-1')
  expect(row?.draftText).toBe('And the plums')
  expect(api.getDraftText('s-1')).toBeUndefined()
})
