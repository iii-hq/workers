// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

/** What the session holds of the composer after a slow or lost save. */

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

const ID = 's_1'
let meta: SessionMeta
let api: ConversationsApi
let root: Root | null = null

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
/** A page of its own, as after a reload. */
async function boot() {
  if (root) await act(async () => root?.unmount())
  root = createRoot(document.createElement('div'))
  await act(async () => root?.render(<Probe />))
}
const land = (text: string | null) => {
  meta = { ...meta, draft: text ?? undefined } as SessionMeta
  return {} as never
}
/** Past the half second a save waits for the next key. */
const later = () => act(async () => vi.advanceTimersByTimeAsync(500))
const write = async (text: string) => {
  await act(async () => api.setDraftText(ID, text))
  await later()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  meta = {
    session_id: ID,
    title: 'A chat',
    description: '',
    status: 'idle',
    metadata: {},
    created_at: 1,
    updated_at: 1,
    message_count: 1,
  }
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockImplementation(async () => [{ ...meta }])
  vi.mocked(getSession).mockImplementation(async () => ({ ...meta }))
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionDraft).mockImplementation(async (_id, text) => land(text))
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('is empty after a message sent while its draft was still being saved', async () => {
  await boot()
  // One message went out before: the last thing saved is an empty draft.
  await write('first')
  await write('')
  let answer = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    (_id, text) =>
      new Promise((resolve) => {
        answer = () => resolve(land(text))
      }),
  )
  await write('second')
  // Sent: the composer is empty, and the save above still runs.
  await write('')
  await act(async () => answer())
  await later()
  expect(meta.draft).toBeUndefined()
  await boot()
  expect(api.getDraftText(ID)).toBeUndefined()
})

it('is empty after a message whose draft was saved although the call failed', async () => {
  await boot()
  await write('first')
  await write('')
  // The answer is lost, not the save.
  vi.mocked(setSessionDraft).mockImplementationOnce(async (_id, text) => {
    land(text)
    throw new Error('timed out')
  })
  await write('second')
  expect(meta.draft).toBe('second')
  await write('')
  expect(meta.draft).toBeUndefined()
  await boot()
  expect(api.getDraftText(ID)).toBeUndefined()
})

it('saves the same words once', async () => {
  await boot()
  await write('hello')
  await write('hello')
  expect(setSessionDraft).toHaveBeenCalledOnce()
})
