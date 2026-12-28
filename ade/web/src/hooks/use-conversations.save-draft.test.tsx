// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { uploadAttachments } from '@/lib/attachments/store'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  listSessions,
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
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: vi.fn(),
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

const picture = () => ({
  id: 'chip',
  name: 'gate.png',
  size: 3,
  type: 'image/png',
  file: new File(['png'], 'gate.png', { type: 'image/png' }),
})

it('a file still on its way is waited for, and the text is saved before it', async () => {
  let stored = () => {}
  vi.mocked(uploadAttachments).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        stored = () =>
          resolve({
            uploaded: [{ attachmentId: 'att-1' }],
            failures: [],
          } as never)
      }),
  )
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    api.setDraftAttachments('s-1', [picture()], { reason: 'attach' } as never)
    const saved = api.saveDraftNow('s-1')
    await vi.waitFor(() =>
      expect(setSessionDraft).toHaveBeenLastCalledWith(
        's-1',
        'And the pears',
        [],
      ),
    )
    stored()
    expect(await saved).toBe(true)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'And the pears', [
    'att-1',
  ])
})

it('a file that could not be stored is not said to be saved, and goes again', async () => {
  vi.mocked(uploadAttachments).mockResolvedValue({
    uploaded: [],
    failures: [],
  } as never)
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    api.setDraftAttachments('s-1', [picture()], { reason: 'attach' } as never)
    expect(await api.saveDraftNow('s-1')).toBe(false)
    vi.mocked(uploadAttachments).mockResolvedValue({
      uploaded: [{ attachmentId: 'att-2' }],
      failures: [],
    } as never)
    expect(await api.saveDraftNow('s-1')).toBe(true)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'And the pears', [
    'att-2',
  ])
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

// Prevents: a message lost by a reload while it waits for the harness, by what
// is typed meanwhile too, and one the composer shows although it was sent.
it('keeps a message that waits for the harness ahead of the draft', async () => {
  const file = { id: 'f', name: 'a', size: 1, type: 't', attachmentId: 'att-1' }
  let sent = () => {}
  await act(async () => {
    sent = api.keepUntilSent('s-1', { text: 'M1', attachments: [file] })
    await vi.advanceTimersByTimeAsync(0)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'M1', ['att-1'])
  await act(async () => {
    api.setDraftText('s-1', 'And the pears')
    await vi.advanceTimersByTimeAsync(5_000)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith(
    's-1',
    'M1\n\nAnd the pears',
    undefined,
  )
  expect(api.getDraftText('s-1')).toBe('And the pears')
  await act(async () => {
    sent()
    await vi.advanceTimersByTimeAsync(0)
  })
  expect(setSessionDraft).toHaveBeenLastCalledWith('s-1', 'And the pears', [])
})
