import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  deleteAttachment,
  fetchCallArguments,
  fetchTranscript,
  fetchTranscriptRange,
  fetchTranscriptTail,
  isInvalidCursorError,
  isMissingFunctionError,
  listSessions,
  loadMoreSessions,
  sessionListHasMore,
  setSessionDraft,
} from './api'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

describe('listSessions', () => {
  // As session-manager does it: `roots` leaves out only what is marked
  // `spawned_by`, and a workflow's sub-agents are not.
  const store = (
    rows: {
      id: string
      parent?: string
      workflow?: boolean
      kind?: 'user' | 'automation'
    }[],
  ) => {
    const call = vi.fn(
      async (
        _fn: string,
        req: { roots?: boolean; cursor?: string; kinds?: string[] },
      ) => {
        const kept = rows.filter(
          (row) =>
            (!req.roots || !row.parent || row.workflow) &&
            (!req.kinds || req.kinds.includes(row.kind ?? 'user')),
        )
        // A cursor names the last row read, not how many were.
        const start = kept.findIndex((row) => row.id === req.cursor) + 1
        const end = start + 200
        return {
          sessions: kept.slice(start, end).map((row) => ({
            session_id: row.id,
            kind: row.kind ?? 'user',
            metadata: row.parent
              ? {
                  parent_session_id: row.parent,
                  ...(row.workflow
                    ? { workflow_run_id: 'run' }
                    : { spawned_by: 'agent' }),
                }
              : {},
          })),
          next_cursor: end < kept.length ? kept[end - 1].id : null,
        }
      },
    )
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
    return call
  }
  const chats = (count: number) =>
    Array.from({ length: count }, (_, i) => ({ id: `chat-${i}` }))
  const agents = Array.from({ length: 250 }, (_, i) => ({
    id: `agent-${i}`,
    parent: 'chat-0',
  }))
  const count = (metas: { session_id: string }[], prefix: string) =>
    metas.filter((meta) => meta.session_id.startsWith(prefix)).length

  // How far Load more went outlives a list read: back to one page.
  beforeEach(async () => {
    store([])
    await listSessions()
  })

  it('reads a store that fits on one page once', async () => {
    const call = store(chats(3))
    expect(await listSessions()).toHaveLength(3)
    // Archived conversations never reach the sidebar (chat-archive §7).
    expect(call.mock.calls).toEqual([
      [
        'session::list',
        { limit: 200, order: 'updated_desc', archived: 'exclude' },
        { timeoutMs: 10_000 },
      ],
    ])
    expect(sessionListHasMore()).toBe(false)
    expect(await loadMoreSessions()).toEqual([])
  })

  it('lists 200 conversations however many sub-agents are newer', async () => {
    const call = store([...agents, ...chats(200)])
    const metas = await listSessions()
    expect(count(metas, 'chat-')).toBe(200)
    expect(count(metas, 'agent-')).toBe(200)
    expect(new Set(metas.map((meta) => meta.session_id)).size).toBe(400)
    expect(call.mock.calls[1][1]).toEqual({
      limit: 200,
      order: 'updated_desc',
      archived: 'exclude',
      kinds: ['user'],
      roots: true,
      side_chats: false,
    })
    // Only sub-agents are left out: there is no older chat to load.
    expect(sessionListHasMore()).toBe(false)
  })

  it('loads the older conversations a page at a time, and a refresh keeps them', async () => {
    store([...agents, ...chats(450)])
    expect(count(await listSessions(), 'chat-')).toBe(200)
    expect(sessionListHasMore()).toBe(true)
    const second = await loadMoreSessions()
    expect(second[0].session_id).toBe('chat-200')
    expect(second).toHaveLength(200)
    expect(sessionListHasMore()).toBe(true)
    expect(count(await listSessions(), 'chat-')).toBe(400)
    expect(await loadMoreSessions()).toHaveLength(50)
    expect(sessionListHasMore()).toBe(false)
  })

  it('fills every page with conversations when a workflow ran sub-agents between them', async () => {
    store(
      chats(450).flatMap((chat) => [
        ...[1, 2, 3].map((n) => ({
          id: `node-${chat.id}-${n}`,
          parent: 'chat-0',
          workflow: true,
        })),
        chat,
      ]),
    )
    expect(count(await listSessions(), 'chat-')).toBe(200)
    const second = await loadMoreSessions()
    expect(count(second, 'chat-')).toBe(200)
    expect(count(second, 'node-')).toBe(0)
    expect(count(await listSessions(), 'chat-')).toBe(400)
    expect(await loadMoreSessions()).toHaveLength(50)
    expect(sessionListHasMore()).toBe(false)
  })

  const runs = (count: number) =>
    Array.from({ length: count }, (_, i) => ({
      id: `run-${i}`,
      kind: 'automation' as const,
    }))

  it('lists the chats and their sub-agents beside any number of newer runs', async () => {
    store([...runs(450), ...agents.slice(0, 5), ...chats(40)])
    const metas = await listSessions()
    expect(count(metas, 'chat-')).toBe(40)
    expect(count(metas, 'agent-')).toBe(5)
    expect(count(metas, 'run-')).toBe(200)
    // The runs go on too, for whoever wants to see them.
    expect(sessionListHasMore()).toBe(true)
    const second = await loadMoreSessions()
    expect(count(second, 'run-')).toBe(200)
    expect(second).toHaveLength(200)
    expect(await loadMoreSessions()).toHaveLength(50)
    expect(sessionListHasMore()).toBe(false)
  })

  it('goes on in both parts, and in neither when one of them fails', async () => {
    const call = store([...runs(300), ...chats(300)])
    await listSessions()
    call.mockRejectedValueOnce(new Error('offline'))
    await expect(loadMoreSessions()).rejects.toThrow('offline')
    const second = await loadMoreSessions()
    expect([count(second, 'chat-'), count(second, 'run-')]).toEqual([100, 100])
    expect(sessionListHasMore()).toBe(false)
  })

  /** Holds back the calls `held` picks, until `release` lets them answer. */
  const holdBack = (
    call: ReturnType<typeof store>,
    held: (req: { roots?: boolean; kinds?: string[] }) => boolean,
  ) => {
    const answer = call.getMockImplementation()
    let release = () => {}
    const gate = new Promise<void>((resolve) => {
      release = resolve
    })
    call.mockImplementation(async (fn, req) => {
      if (held(req)) await gate
      return answer ? answer(fn, req) : { sessions: [], next_cursor: null }
    })
    return () => {
      if (answer) call.mockImplementation(answer)
      release()
    }
  }
  /** Until everything that isn't held back has answered. */
  const settle = () => new Promise((resolve) => setTimeout(resolve))

  it('does not go back when Load more finishes while the list is read again', async () => {
    const call = store([...runs(700), ...chats(700)])
    await listSessions()
    // The chats are read by then, the runs are not.
    const release = holdBack(
      call,
      (req) => req.kinds?.includes('automation') === true && !('cursor' in req),
    )
    const again = listSessions()
    await settle()
    await loadMoreSessions()
    release()
    const metas = await again
    expect([count(metas, 'chat-'), count(metas, 'run-')]).toEqual([400, 400])
    const third = await loadMoreSessions()
    expect(third[0].session_id).toBe('chat-400')
    expect([count(third, 'chat-'), count(third, 'run-')]).toEqual([200, 200])
  })

  const newer = Array.from({ length: 300 }, (_, i) => ({ id: `new-${i}` }))

  it('goes on from the newest read of the list, whichever answers last', async () => {
    const release = holdBack(store(chats(900)), (req) => req.roots === true)
    const old = listSessions()
    await settle()
    store([...newer, ...chats(900)])
    await listSessions()
    release()
    await old
    const metas = await loadMoreSessions()
    expect(metas[0].session_id).toBe('new-200')
  })

  it('drops its page when the list is read again during Load more, and skips nothing', async () => {
    const call = store(chats(900))
    await listSessions()
    const release = holdBack(call, (req) => 'cursor' in req)
    const older = loadMoreSessions()
    await settle()
    store([...newer, ...chats(900)])
    await listSessions()
    release()
    expect(await older).toEqual([])
    expect((await loadMoreSessions())[0].session_id).toBe('new-200')
  })

  it('takes each session once from a session-manager that knows no kinds', async () => {
    const call = store(chats(450))
    const answer = call.getMockImplementation()
    call.mockImplementation(async (fn, { kinds: _unknown, ...req }) =>
      answer ? answer(fn, req) : { sessions: [], next_cursor: null },
    )
    expect(await listSessions()).toHaveLength(200)
    expect(await loadMoreSessions()).toHaveLength(200)
    expect(await loadMoreSessions()).toHaveLength(50)
    expect(sessionListHasMore()).toBe(false)
  })

  it('does not move Load more on for a caller that shows only some rows', async () => {
    store(chats(450))
    await listSessions()
    // Nine listed chats went: the first page would now end nine further on.
    store(chats(450).slice(9))
    await listSessions({ keepPosition: true })
    store(chats(450))
    expect((await loadMoreSessions())[0].session_id).toBe('chat-200')
  })

  it('keeps its place when a page fails', async () => {
    const call = store(chats(450))
    await listSessions()
    call.mockRejectedValueOnce(new Error('offline'))
    await expect(loadMoreSessions()).rejects.toThrow('offline')
    expect(sessionListHasMore()).toBe(true)
    expect((await loadMoreSessions())[0].session_id).toBe('chat-200')
  })
})

describe('setSessionDraft', () => {
  const call = vi.fn()
  /** The next save waits for it: not for the usual five minutes. */
  const IN_TIME = { timeoutMs: 5_000 }
  let change: (state: string) => void
  let connection: string

  beforeEach(() => {
    call.mockReset()
    call.mockResolvedValue({ draft: null, attachments: [] })
    connection = 'connected'
    vi.mocked(getIiiClient).mockResolvedValue({
      call,
      addConnectionStateListener: (listener: typeof change) => {
        change = listener
        listener(connection)
        return () => {}
      },
    } as never)
  })

  it('waits for the connection, and only then its time runs', async () => {
    connection = 'reconnecting'
    const saved = setSessionDraft('s-1', 'half a thought')
    await vi.waitFor(() => expect(change).toBeDefined())
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(call).not.toHaveBeenCalled()
    change('connected')
    await saved
    expect(call).toHaveBeenCalledOnce()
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
      IN_TIME,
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
      IN_TIME,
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
      IN_TIME,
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

it('fetchCallArguments gives the arguments of the calls in the entries', async () => {
  const content = [
    { type: 'text', text: 'Looking' },
    { type: 'function_call', id: 'c1', function_id: 'f', arguments: { a: 1 } },
    // As the harness wrapped them once: the payload is JSON text.
    {
      type: 'function_call',
      id: 'c2',
      function_id: 'shell::exec',
      arguments: { description: 'Looks', payload: '{"cwd":"/other"}' },
    },
  ]
  const call = vi.fn().mockResolvedValue({
    messages: [
      { entry_id: 'e1', message: { role: 'assistant', content } },
      { entry_id: 'e2', message: { role: 'user', content: [] } },
    ],
  })
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  expect([...(await fetchCallArguments('s-1', ['e1', 'e2']))]).toEqual([
    ['c1', { a: 1 }],
    ['c2', { cwd: '/other' }],
  ])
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
