// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { onComposerRefill } from '@/lib/composer-refills'
import { getIiiClient } from '@/lib/iii-client'
import { getSession, listSessions, setSessionDraft } from '@/lib/sessions/api'
import {
  type SessionDirectoryHandlers,
  subscribeSessionDirectory,
} from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(),
  subscribeSessionTranscript: () => () => {},
}))

/**
 * A chat is announced without its record. A fork is created with words in its
 * draft: whoever opens it before the record is read keeps both, the words and
 * what they typed.
 */
const record: SessionMeta = {
  session_id: 'copy',
  title: 'Webhook retries (fork)',
  description: '',
  status: 'idle',
  metadata: {},
  created_at: 5,
  updated_at: 5,
  message_count: 1,
  draft: 'try it',
}
let api: ConversationsApi
let root: Root
let handlers: SessionDirectoryHandlers
let answer: (meta: SessionMeta) => void
const refill = vi.fn()
let forget: () => void

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  localStorage.clear()
  root = createRoot(document.createElement('div'))
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(subscribeSessionDirectory).mockImplementation((_client, given) => {
    handlers = given
    return () => {}
  })
  vi.mocked(listSessions).mockResolvedValue([])
  vi.mocked(getSession).mockReturnValue(
    new Promise((resolve) => (answer = resolve)),
  )
  vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
  forget = onComposerRefill('copy', refill)
  await act(async () => root.render(<Probe />))
  await pass(0)
  await act(async () =>
    handlers.onCreated?.({
      session_id: 'copy',
      title: record.title,
      description: '',
      status: 'idle',
      forked_from: 'main',
      created_at: 5,
    } as never),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  forget()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a chat known only by its event', () => {
  it('shows the draft it was created with once its record is read', async () => {
    expect(api.getDraftText('copy')).toBeUndefined()
    await act(async () => answer(record))
    expect(api.getDraftText('copy')).toBe('try it')
    expect(refill).toHaveBeenCalledTimes(1)
    await pass(2_000)
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  // Prevents: a first letter that replaces the words in the copy.
  it('saves nothing before, and keeps the words ahead of what was typed', async () => {
    act(() => api.setDraftText('copy', 'and the plums'))
    await pass(2_000)
    expect(setSessionDraft).not.toHaveBeenCalled()
    await act(async () => answer(record))
    expect(api.getDraftText('copy')).toBe('try it\n\nand the plums')
    expect(refill).toHaveBeenCalledTimes(1)
    await pass(2_000)
    expect(vi.mocked(setSessionDraft).mock.calls).toEqual([
      ['copy', 'try it\n\nand the plums', undefined],
    ])
  })

  it('saves what was typed when there was no draft, and touches no composer', async () => {
    act(() => api.setDraftText('copy', 'mine'))
    await act(async () => answer({ ...record, draft: undefined }))
    await pass(2_000)
    expect(vi.mocked(setSessionDraft).mock.calls).toEqual([
      ['copy', 'mine', undefined],
    ])
    expect(refill).not.toHaveBeenCalled()
  })

  // Prevents: words typed in a chat that was closed at once, never saved.
  it('reads the record again when the chat was closed before it came', async () => {
    let close = () => {}
    act(() => {
      close = api.watchConversation('copy')
    })
    act(() => api.setDraftText('copy', 'and the plums'))
    act(() => close())
    await act(async () => answer(record))
    expect(api.getDraftText('copy')).toBe('and the plums')
    act(() => {
      api.watchConversation('copy')
    })
    await pass(0)
    expect(api.getDraftText('copy')).toBe('try it\n\nand the plums')
    await pass(2_000)
    expect(vi.mocked(setSessionDraft).mock.calls).toEqual([
      ['copy', 'try it\n\nand the plums', undefined],
    ])
  })

  // Prevents: a list read again that takes an open composer apart.
  it('is an ordinary chat afterwards', async () => {
    await act(async () => answer(record))
    act(() => api.setDraftText('copy', 'hello'))
    await pass(2_000)
    refill.mockClear()
    vi.mocked(listSessions).mockResolvedValue([{ ...record, draft: 'hello' }])
    await act(async () => api.retryConversations())
    await pass(2_000)
    expect(api.getDraftText('copy')).toBe('hello')
    expect(refill).not.toHaveBeenCalled()
  })
})
