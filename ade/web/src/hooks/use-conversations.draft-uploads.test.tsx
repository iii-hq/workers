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

/** A file of the draft that is sent, put back or taken out around its upload. */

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
const shot: Attachment = {
  id: 'shot',
  name: 'image.png',
  size: 1,
  type: 'image/png',
  file: new File(['x'], 'image.png', { type: 'image/png' }),
}

let api: ConversationsApi
let root: Root
/** Ends the upload that is running. */
let arrive: (error?: Error) => Promise<void>

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

const draft = (
  attachments: Attachment[],
  reason: 'attach' | 'submit' | 'remove',
) =>
  act(async () => {
    api.setDraftAttachments(id, attachments, { reason })
    await vi.waitFor(() => expect(putAttachment).toHaveBeenCalled())
  })
const ids = (files: Attachment[]) => files.map((a) => a.attachmentId)

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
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
  vi.mocked(putAttachment).mockImplementation(
    ({ name, mime }) =>
      new Promise((resolve, reject) => {
        arrive = (error) =>
          act(async () => {
            if (error) return reject(error)
            const block = { attachment_id: 'a_1', name, mime, size: 1 }
            resolve({ block: { type: 'file', ...block } } as never)
          })
      }),
  )
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
  await draft([shot], 'attach')
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('a message sent during the upload goes out with it', async () => {
  await draft([], 'submit')
  const message = api.takeDraftUploads([shot])
  await arrive()
  expect(ids(await message)).toEqual(['a_1'])
  expect(putAttachment).toHaveBeenCalledOnce()
  expect(deleteAttachment).not.toHaveBeenCalled()
})

it('the copy waits for a message that asks only after the upload', async () => {
  await draft([], 'submit')
  await arrive()
  expect(ids(await api.takeDraftUploads([shot]))).toEqual(['a_1'])
  expect(deleteAttachment).not.toHaveBeenCalled()
})

it('a message sent before the composer knows the id has it too', async () => {
  await arrive()
  await draft([], 'submit')
  expect(ids(await api.takeDraftUploads([shot]))).toEqual(['a_1'])
})

it('a message that was not sent leaves its file to the draft', async () => {
  await draft([], 'submit')
  await draft([shot], 'attach')
  await draft([], 'remove')
  await arrive()
  expect(deleteAttachment).toHaveBeenCalledExactlyOnceWith({
    session_id: id,
    attachment_id: 'a_1',
  })
})

it('a chip that comes back without an id after its copy was deleted is stored anew', async () => {
  await arrive()
  await draft([], 'remove')
  expect(deleteAttachment).toHaveBeenCalledOnce()
  await draft([shot], 'attach')
  await vi.waitFor(() => expect(putAttachment).toHaveBeenCalledTimes(2))
})

it('a message stores a file itself whose upload failed', async () => {
  await arrive(new Error('down'))
  await draft([], 'submit')
  expect(ids(await api.takeDraftUploads([shot]))).toEqual([undefined])
})

it('a file whose upload failed is tried again with the next one', async () => {
  await arrive(new Error('down'))
  await draft([shot, { ...shot, id: 'other' }], 'attach')
  await vi.waitFor(() => expect(putAttachment).toHaveBeenCalledTimes(2))
  await arrive()
  expect(ids(api.getDraftAttachments(id) ?? [])).toEqual(['a_1', undefined])
})
