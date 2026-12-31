// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  deleteAttachment,
  fetchTranscriptTail,
  getSession,
  listSessions,
  putAttachment,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

/** One file of the draft takes another's place, as a drawn-on picture does. */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  putAttachment: vi.fn(),
  deleteAttachment: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

const id = 'chat'
const meta: SessionMeta = {
  session_id: id,
  title: 'Chat',
  description: '',
  status: 'done',
  metadata: {},
  created_at: 1,
  updated_at: 2,
  message_count: 1,
}
const picture = (chip: string, attachmentId?: string): Attachment => ({
  id: chip,
  name: 'image.png',
  size: 1,
  type: 'image/png',
  file: new File([chip], 'image.png', { type: 'image/png' }),
  ...(attachmentId ? { attachmentId } : {}),
})

let api: ConversationsApi
let root: Root

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([meta])
  vi.mocked(getSession).mockResolvedValue(meta)
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(deleteAttachment).mockResolvedValue({ deleted: true } as never)
  vi.mocked(setSessionDraft).mockResolvedValue({ draft: null, attachments: [] })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const saved = () =>
  vi
    .mocked(setSessionDraft)
    .mock.calls.map(([, , attachmentIds]) => attachmentIds)

// Prevents: a draft with neither picture, when the tab closes in between.
it('lets the old copy go only once the new one is stored', async () => {
  let arrive = () => {}
  vi.mocked(putAttachment).mockImplementation(
    ({ name, mime }) =>
      new Promise((resolve) => {
        const block = { attachment_id: 'a_new', name, mime, size: 1 }
        arrive = () => resolve({ block: { type: 'file', ...block } } as never)
      }),
  )
  const old = picture('old', 'a_old')
  await act(async () =>
    api.setDraftAttachments(id, [old], { reason: 'attach' }),
  )
  await act(async () => {
    api.setDraftAttachments(id, [picture('new')], { reason: 'replace' })
    await vi.waitFor(() => expect(putAttachment).toHaveBeenCalledOnce())
  })
  expect(deleteAttachment).not.toHaveBeenCalled()
  await act(async () => arrive())
  await vi.waitFor(() =>
    expect(deleteAttachment).toHaveBeenCalledExactlyOnceWith({
      session_id: id,
      attachment_id: 'a_old',
    }),
  )
  // The draft names the new one before the old one goes.
  expect(saved().at(-1)).toEqual(['a_new'])
  expect(
    vi.mocked(setSessionDraft).mock.invocationCallOrder.at(-1),
  ).toBeLessThan(vi.mocked(deleteAttachment).mock.invocationCallOrder[0])
})

// Prevents: both pictures gone after a reload, because the store was away.
it('keeps the old copy in the draft while the new one can’t be stored', async () => {
  vi.mocked(putAttachment).mockRejectedValue(new Error('store is away'))
  await act(async () =>
    api.setDraftAttachments(id, [picture('old', 'a_old')], {
      reason: 'attach',
    }),
  )
  await act(async () =>
    api.setDraftAttachments(id, [picture('new')], { reason: 'replace' }),
  )
  await vi.waitFor(() => expect(saved().at(-1)).toEqual(['a_old']), 2_000)
  expect(putAttachment).toHaveBeenCalled()
  expect(deleteAttachment).not.toHaveBeenCalled()

  // The message goes out, with the new one: nothing needs the old one now.
  await act(async () => api.setDraftAttachments(id, [], { reason: 'submit' }))
  await vi.waitFor(() =>
    expect(deleteAttachment).toHaveBeenCalledExactlyOnceWith({
      session_id: id,
      attachment_id: 'a_old',
    }),
  )
  expect(saved().at(-1)).toEqual([])
})
