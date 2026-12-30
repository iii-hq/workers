// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { withOwnNames } from '@/lib/attachments/names'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  putAttachment,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

/** Two files of one name, put into a chat that has the name already. */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  putAttachment: vi.fn(),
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
  vi.mocked(setSessionDraft).mockResolvedValue({ draft: null, attachments: [] })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

// Prevents: `image-2.png` and `image-2-2.png`, since the first one has the
// second one's name by the time that is stored.
it('they become the next two numbers', async () => {
  const there = [{ name: 'image.png' }]
  vi.mocked(putAttachment).mockImplementation(async ({ name, mime }) => {
    const [stored] = withOwnNames([{ name }], there)
    there.push(stored)
    const attachment_id = `a_${there.length}`
    const block = { attachment_id, name: stored.name, mime, size: 1 }
    return { block: { type: 'file', ...block } } as never
  })
  const picked = (): Attachment => ({
    id: crypto.randomUUID(),
    name: 'image.png',
    size: 1,
    type: 'image/png',
    file: new File(['x'], 'image.png', { type: 'image/png' }),
  })
  const chips = withOwnNames([picked(), picked()])
  await act(async () => {
    api.setDraftAttachments(id, chips, { reason: 'attach' })
    await vi.waitFor(() => expect(putAttachment).toHaveBeenCalledTimes(2))
  })
  await vi.waitFor(() =>
    expect(api.getDraftAttachments(id)?.map(({ name }) => name)).toEqual([
      'image-2.png',
      'image-3.png',
    ]),
  )
})
