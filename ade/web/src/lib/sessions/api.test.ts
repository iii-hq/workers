import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  deleteAttachment,
  fetchTranscript,
  fetchTranscriptRange,
  fetchTranscriptTail,
  isInvalidCursorError,
  isMissingFunctionError,
  listOlderSessions,
  listSessions,
  sessionListHasMore,
  setSessionDraft,
} from './api'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

/** Answers for what people start; there are no runs unless a test says so. */
const call = vi.fn()
const runs = vi.fn()
const mockList = () => {
  call.mockReset()
  runs.mockReset().mockResolvedValue({ sessions: [], next_cursor: null })
  vi.mocked(getIiiClient).mockResolvedValue({
    call: (id: string, request: { kinds: string[] }, options: unknown) =>
      (request.kinds[0] === 'user' ? call : runs)(id, request, options),
  } as never)
}

describe('listSessions', () => {
  beforeEach(mockList)

  // The Projects tab counts from the pages read: "N+" when more are left.
  // Archived conversations never reach the sidebar (chat-archive §7).
  it('says whether the page stopped short of the whole list', async () => {
    call.mockResolvedValueOnce({ sessions: [], next_cursor: 'c2' })
    await listSessions()
    expect(call).toHaveBeenCalledWith(
      'session::list',
      {
        limit: 200,
        order: 'updated_desc',
        archived: 'exclude',
        kinds: ['user'],
      },
      { timeoutMs: 10_000 },
    )
    expect(sessionListHasMore()).toBe(true)
    call.mockResolvedValueOnce({ sessions: [], next_cursor: null })
    await listSessions()
    expect(sessionListHasMore()).toBe(false)
  })

  // Prevents: an empty chat list, because the newest 200 are all runs of a
  // workflow.
  it('lists the chats whatever ran beside them', async () => {
    const at = (session_id: string, updated_at: number) => ({
      session_id,
      updated_at,
    })
    call.mockResolvedValueOnce({ sessions: [at('chat', 1)] })
    runs.mockResolvedValueOnce({
      sessions: [at('run-2', 3), at('run-1', 2)],
      next_cursor: 'r1',
    })
    const ids = (await listSessions()).map((meta) => meta.session_id)
    expect(ids).toEqual(['run-2', 'run-1', 'chat'])
    expect(runs.mock.lastCall?.[1]).toMatchObject({
      kinds: ['automation', 'e2e'],
    })
    // Only the part that has more is read on.
    expect(sessionListHasMore()).toBe(true)
    runs.mockResolvedValueOnce({ sessions: [at('run-0', 0)] })
    expect(await listOlderSessions()).toEqual([at('run-0', 0)])
    expect(runs.mock.lastCall?.[1]).toMatchObject({ cursor: 'r1' })
    expect(call).toHaveBeenCalledTimes(1)
    expect(sessionListHasMore()).toBe(false)
  })

  it('shows a chat once where kinds are unknown', async () => {
    const all = { sessions: [{ session_id: 'chat', updated_at: 1 }] }
    call.mockResolvedValueOnce(all)
    runs.mockResolvedValueOnce(all)
    expect(await listSessions()).toEqual(all.sessions)
  })
})

describe('listOlderSessions', () => {
  const page = (id: string, next_cursor: string | null) => ({
    sessions: [{ session_id: id }],
    next_cursor,
  })
  beforeEach(mockList)

  it('reads on from the end of the last page until there is none', async () => {
    call.mockResolvedValueOnce(page('new', 'c1'))
    await listSessions()
    call.mockResolvedValueOnce(page('old', 'c2'))
    expect(await listOlderSessions()).toEqual([{ session_id: 'old' }])
    expect(call).toHaveBeenLastCalledWith(
      'session::list',
      {
        limit: 200,
        order: 'updated_desc',
        archived: 'exclude',
        kinds: ['user'],
        cursor: 'c1',
      },
      { timeoutMs: 10_000 },
    )
    call.mockResolvedValueOnce(page('oldest', null))
    expect(await listOlderSessions()).toEqual([{ session_id: 'oldest' }])
    expect(call.mock.lastCall?.[1]).toMatchObject({ cursor: 'c2' })
    expect(sessionListHasMore()).toBe(false)
    expect(await listOlderSessions()).toEqual([])
    expect(call).toHaveBeenCalledTimes(3)
  })

  it('drops a page the list was read again under', async () => {
    call.mockResolvedValueOnce(page('new', 'c1'))
    await listSessions()
    let answer!: (value: unknown) => void
    call.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
    const older = listOlderSessions()
    await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(2))
    call.mockResolvedValueOnce(page('newer', 'c9'))
    await listSessions()
    answer(page('old', null))
    expect(await older).toEqual([])
    call.mockResolvedValueOnce(page('next', null))
    await listOlderSessions()
    expect(call.mock.lastCall?.[1]).toMatchObject({ cursor: 'c9' })
  })

  it('stays where it is after a failure', async () => {
    call.mockResolvedValueOnce(page('new', 'c1'))
    await listSessions()
    call.mockRejectedValueOnce(new Error('offline'))
    await expect(listOlderSessions()).rejects.toThrow('offline')
    call.mockResolvedValueOnce(page('old', null))
    await listOlderSessions()
    expect(call.mock.lastCall?.[1]).toMatchObject({ cursor: 'c1' })
  })

  it('keeps the end of the newest list when an older answer comes in late', async () => {
    let late!: (value: unknown) => void
    call.mockReturnValueOnce(new Promise((resolve) => (late = resolve)))
    const first = listSessions()
    await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(1))
    call.mockResolvedValueOnce(page('newer', 'c9'))
    await listSessions()
    late(page('new', null))
    await first
    call.mockResolvedValueOnce(page('next', null))
    await listOlderSessions()
    expect(call.mock.lastCall?.[1]).toMatchObject({ cursor: 'c9' })
  })
})

describe('setSessionDraft', () => {
  const call = vi.fn()
  // It is made again when it fails, so it says so before minutes went by.
  const soon = { timeoutMs: 15_000 }

  beforeEach(() => {
    call.mockReset()
    call.mockResolvedValue({ draft: null, attachments: [] })
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  /* A keystroke save must leave the parked attachments alone: the server
     treats an OMITTED list as "unchanged" and an empty one as "clear". */
  it('omits attachment_ids on a text-only save', async () => {
    await setSessionDraft('s-1', 'half a thought')
    expect(call).toHaveBeenCalledWith(
      'session::set-draft',
      {
        session_id: 's-1',
        draft: 'half a thought',
      },
      soon,
    )
  })

  it('sends the parked list in chip order when given', async () => {
    await setSessionDraft('s-1', 'see attached', ['a_2', 'a_1'])
    expect(call).toHaveBeenCalledWith(
      'session::set-draft',
      {
        session_id: 's-1',
        draft: 'see attached',
        attachment_ids: ['a_2', 'a_1'],
      },
      soon,
    )
  })

  /* The post-send clear: no text AND an explicit empty list, so the server
     draft is fully emptied in one write. */
  it('sends an explicit empty list when clearing', async () => {
    await setSessionDraft('s-1', null, [])
    expect(call).toHaveBeenCalledWith(
      'session::set-draft',
      {
        session_id: 's-1',
        attachment_ids: [],
      },
      soon,
    )
  })

  it('returns what the server now holds', async () => {
    call.mockResolvedValue({ draft: 'x', attachments: [] })
    await expect(setSessionDraft('s-1', 'x')).resolves.toEqual({
      draft: 'x',
      attachments: [],
    })
  })
})

describe('deleteAttachment', () => {
  it('releases one stored attachment by id', async () => {
    const call = vi.fn().mockResolvedValue({ deleted: true })
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
    await expect(
      deleteAttachment({ session_id: 's-1', attachment_id: 'a_1' }),
    ).resolves.toEqual({ deleted: true })
    expect(call).toHaveBeenCalledWith('session::delete-attachment', {
      session_id: 's-1',
      attachment_id: 'a_1',
    })
  })
})

describe('fetchTranscript', () => {
  const call = vi.fn()

  beforeEach(() => {
    call.mockReset()
    call.mockResolvedValue({ messages: [], next_cursor: null })
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  /* Opening a session must not pull every past screenshot: the bytes stay in
     the store and the chips fetch them on view. */
  it('leaves image bytes out by default', async () => {
    await fetchTranscript('s-1')
    expect(call).toHaveBeenCalledTimes(1)
    expect(call.mock.calls[0][0]).toBe('session::messages')
    expect(call.mock.calls[0][1]).toMatchObject({
      session_id: 's-1',
      include_custom: true,
      include_image_data: false,
    })
  })

  /* An export or a compaction hands the transcript on, and the pictures
     have to come with it. Omitting the flag (not sending `true`) keeps the
     payload identical to what older workers already accept. */
  it('omits the flag when the caller wants the bytes', async () => {
    await fetchTranscript('s-1', { includeImageData: true })
    expect(call.mock.calls[0][1]).not.toHaveProperty('include_image_data')
  })

  it('carries the flag onto every page', async () => {
    call
      .mockResolvedValueOnce({
        messages: [{ entry_id: 'e1' }],
        next_cursor: 'c2',
      })
      .mockResolvedValueOnce({
        messages: [{ entry_id: 'e2' }],
        next_cursor: null,
      })
    const items = await fetchTranscript('s-1')
    expect(items.map((i) => i.entry_id)).toEqual(['e1', 'e2'])
    expect(call).toHaveBeenCalledTimes(2)
    for (const entry of call.mock.calls) {
      expect(entry[1]).toMatchObject({ include_image_data: false })
    }
    expect(call.mock.calls[1][1]).toMatchObject({ cursor: 'c2' })
  })
})

describe('fetchTranscriptTail', () => {
  const call = vi.fn()

  beforeEach(() => {
    call.mockReset()
    call.mockResolvedValue({ messages: [], has_more: false })
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  /* The opening page: only the limit, and never the image bytes. The anchor
     fields are omitted rather than sent as undefined so the payload is what
     the worker's schema expects. */
  it('sends the block limit and leaves image bytes out', async () => {
    await fetchTranscriptTail('s-1', { limit: 15 })
    expect(call).toHaveBeenCalledTimes(1)
    expect(call.mock.calls[0][0]).toBe('session::messages-tail')
    expect(call.mock.calls[0][1]).toEqual({
      session_id: 's-1',
      limit: 15,
      include_custom: true,
      include_image_data: false,
    })
  })

  it('passes the anchors only when given', async () => {
    await fetchTranscriptTail('s-1', {
      limit: 25,
      beforeEntryId: 'e_old',
      untilEntryId: 'e_target',
    })
    expect(call.mock.calls[0][1]).toMatchObject({
      before_entry_id: 'e_old',
      until_entry_id: 'e_target',
    })
    await fetchTranscriptTail('s-1', { limit: 25, beforeEntryId: 'e_old' })
    expect(call.mock.calls[1][1]).not.toHaveProperty('until_entry_id')
  })

  it('answers with the page, its edge, and whether more exists', async () => {
    call.mockResolvedValue({
      messages: [{ entry_id: 'e1' }, { entry_id: 'e2' }, { bogus: true }],
      has_more: true,
      oldest_entry_id: 'e1',
    })
    await expect(fetchTranscriptTail('s-1', { limit: 15 })).resolves.toEqual({
      items: [{ entry_id: 'e1' }, { entry_id: 'e2' }],
      hasMore: true,
      oldestEntryId: 'e1',
    })
  })

  it('reports an empty session as having nothing above it', async () => {
    await expect(fetchTranscriptTail('s-1', { limit: 15 })).resolves.toEqual({
      items: [],
      hasMore: false,
    })
  })
})

describe('fetchTranscriptRange', () => {
  const call = vi.fn()

  beforeEach(() => {
    call.mockReset()
    call.mockResolvedValue({ messages: [], next_cursor: null })
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('selects by id list and loops the cursor', async () => {
    call
      .mockResolvedValueOnce({
        messages: [{ entry_id: 'a' }],
        next_cursor: 'c2',
      })
      .mockResolvedValueOnce({
        messages: [{ entry_id: 'b' }],
        next_cursor: null,
      })
    const items = await fetchTranscriptRange('s-1', { entryIds: ['a', 'b'] })
    expect(items.map((i) => i.entry_id)).toEqual(['a', 'b'])
    expect(call).toHaveBeenCalledTimes(2)
    expect(call.mock.calls[0][0]).toBe('session::messages-range')
    expect(call.mock.calls[0][1]).toEqual({
      session_id: 's-1',
      entry_ids: ['a', 'b'],
      include_image_data: false,
    })
    expect(call.mock.calls[1][1]).toMatchObject({
      entry_ids: ['a', 'b'],
      cursor: 'c2',
    })
  })

  it('selects by span', async () => {
    await fetchTranscriptRange('s-1', { fromEntryId: 'a', toEntryId: 'z' })
    expect(call.mock.calls[0][1]).toEqual({
      session_id: 's-1',
      from_entry_id: 'a',
      to_entry_id: 'z',
      include_image_data: false,
    })
  })
})

describe('paging error classification', () => {
  /* The SDK rejects with the wire object; an older worker answers a call to
     the paging reader with the engine's function_not_found. */
  it('recognises a worker without the paging reader', () => {
    expect(
      isMissingFunctionError({
        code: 'function_not_found',
        message: 'Function session::messages-tail not found',
      }),
    ).toBe(true)
    expect(
      isMissingFunctionError({
        code: 'invocation_failed',
        message: 'handler error: session/invalid_request: no selector',
      }),
    ).toBe(false)
  })

  it('recognises a moved leaf', () => {
    expect(
      isInvalidCursorError({
        code: 'invocation_failed',
        message:
          'handler error: session/invalid_cursor: e_x is not on the active path',
      }),
    ).toBe(true)
    expect(isInvalidCursorError(new Error('network down'))).toBe(false)
  })
})
