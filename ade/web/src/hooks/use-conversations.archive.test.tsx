// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  refreshChatCapabilities,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getSession,
  listArchivedSessions,
  listSessions,
  setSessionArchived,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/chat-capabilities', async (original) => {
  const real = await original<typeof import('@/lib/chat-capabilities')>()
  return {
    ...real,
    refreshChatCapabilities: vi.fn(real.refreshChatCapabilities),
  }
})
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  listArchivedSessions: vi.fn(),
  setSessionArchived: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root

const session = (id: string, archived_at?: number): SessionMeta => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: archived_at === undefined ? {} : { archived_at },
  created_at: 1,
  updated_at: 1,
  message_count: 2,
})

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
async function boot(archive = true) {
  setChatCapabilitiesForTests({
    ...NO_CHAT_CAPABILITIES,
    loaded: true,
    archive,
  })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => {})
}

const listed = () => api.conversations.filter((c) => !c.draft).map((c) => c.id)
const archived = () => api.archivedConversations.chats.map((c) => c.id)
const set = (id: string, to: boolean) => api.archivedConversations.set(id, to)
/** What any device does to a chat's archive mark reaches this one as an event. */
const heard = (id: string, at: number | undefined, timestamp: number) =>
  act(async () =>
    vi
      .mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({
        session_id: id,
        title: id,
        description: '',
        metadata: at === undefined ? {} : { archived_at: at },
        timestamp,
      } as never),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([session('a'), session('b')])
  vi.mocked(listArchivedSessions).mockResolvedValue({ sessions: [], end: null })
  vi.mocked(setSessionArchived).mockResolvedValue()
  vi.mocked(getSession).mockImplementation(async (id) => session(id))
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

describe('archiving a chat', () => {
  it('moves it at the click, and asks the engine without a date', async () => {
    await boot()
    let answer = () => {}
    vi.mocked(setSessionArchived).mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    let done: ReturnType<typeof set> | undefined
    await act(async () => {
      done = set('b', true)
    })
    expect(setSessionArchived).toHaveBeenCalledExactlyOnceWith('b', true)
    expect([listed(), archived()]).toEqual([['a'], ['b']])
    await act(async () => answer())
    expect(await done).toEqual({ archived: true })
    expect([listed(), archived()]).toEqual([['a'], ['b']])
  })

  it('puts it back when the engine refuses, and hands on why', async () => {
    await boot()
    const refused = { code: 'session/invalid_request', message: 'a sub-agent' }
    vi.mocked(setSessionArchived).mockRejectedValue(refused)
    let result: unknown
    await act(async () => {
      result = await set('b', true)
    })
    expect(result).toEqual({ archived: false, error: refused })
    expect([listed().sort(), archived()]).toEqual([['a', 'b'], []])
  })

  it('keeps the open chat open, and lets go of one archived elsewhere', async () => {
    await boot()
    await act(async () => api.select('b'))
    await act(async () => void (await set('b', true)))
    expect(api.active?.id).toBe('b')
    await act(async () => api.select('a'))
    expect(api.active?.id).toBe('a')
    await act(async () => void (await set('b', false)))
    await act(async () => api.select('b'))
    await act(async () => api.select('a'))
    await heard('a', 50, 50)
    expect(api.active?.id).not.toBe('a')
  })

  it('keeps a sub-agent open with its chat, and lets go once both are back', async () => {
    const sub = {
      ...session('sub'),
      metadata: { parent_session_id: 'b', spawned_by: 'x' },
    }
    vi.mocked(listSessions).mockResolvedValue([session('a'), session('b'), sub])
    await boot()
    await act(async () => api.select('sub'))
    await act(async () => void (await set('b', true)))
    expect([listed(), archived()]).toEqual([['a'], ['b']])
    expect(api.archivedConversations.below.map((c) => c.id)).toEqual(['sub'])
    expect(api.active?.id).toBe('sub')
    await act(async () => void (await set('b', false)))
    expect(api.archivedConversations.below).toEqual([])
    // Archived elsewhere now: another chat takes over.
    await heard('b', 100, 100)
    expect(api.active?.id).not.toBe('sub')
  })

  it('follows another device that brings it back while the call is on its way', async () => {
    await boot()
    let answer = () => {}
    vi.mocked(setSessionArchived).mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await act(async () => void set('b', true))
    await heard('b', 100, 100)
    await heard('b', undefined, 101)
    expect(archived()).toEqual(['b'])
    await act(async () => answer())
    await act(async () => {})
    expect([listed().sort(), archived()]).toEqual([['a', 'b'], []])
  })

  it('follows another device that archives it again while the undo is on its way', async () => {
    await boot()
    const answers: (() => void)[] = []
    vi.mocked(setSessionArchived).mockImplementation(
      () => new Promise((resolve) => answers.push(resolve)),
    )
    vi.mocked(listSessions).mockClear()
    vi.mocked(listSessions).mockResolvedValue([session('a')])
    await act(async () => void set('b', true))
    await act(async () => void set('b', false))
    await act(async () => answers.shift()?.())
    await heard('b', undefined, 101)
    await heard('b', 102, 102)
    vi.mocked(getSession).mockImplementation(async (id) => session(id, 102))
    await act(async () => answers.shift()?.())
    await act(async () => {})
    expect(archived()).toEqual(['b'])
    // Two clicks waited for the answer; it is dealt with once.
    expect(listSessions).toHaveBeenCalledOnce()
  })

  it('reads the list again when a chat comes back, once for many', async () => {
    const many = ['m1', 'm2', 'm3', 'm4']
    vi.mocked(listSessions).mockResolvedValue(many.map((id) => session(id)))
    await boot()
    for (const id of many) await act(async () => void (await set(id, true)))
    vi.mocked(listSessions).mockClear()
    await act(async () => void (await set('m1', false)))
    expect(listSessions).toHaveBeenCalledOnce()

    vi.mocked(setSessionArchived).mockClear()
    vi.mocked(setSessionArchived).mockImplementation(async (id) => {
      if (id === 'm3') throw new Error('refused')
    })
    vi.mocked(getSession).mockImplementation(async (id) => session(id, 5))
    vi.mocked(listSessions).mockResolvedValue([session('m1')])
    let still: string[] = []
    await act(async () => {
      still = await api.archivedConversations.bringBack(['m2', 'm3', 'm4'])
    })
    expect(still).toEqual(['m3'])
    expect(vi.mocked(setSessionArchived).mock.calls).toEqual([
      ['m2', false],
      ['m3', false],
      ['m4', false],
    ])
    expect(listSessions).toHaveBeenCalledTimes(2)
    expect(archived()).toEqual(['m3'])
  })

  it('does not jump when the archive is heard of after it was undone', async () => {
    await boot()
    const answers: (() => void)[] = []
    vi.mocked(setSessionArchived).mockImplementation(
      () => new Promise((resolve) => answers.push(resolve)),
    )
    await act(async () => void set('b', true))
    await act(async () => void set('b', false))
    await heard('b', 100, 100)
    expect(archived()).toEqual([])
    await act(async () => answers.shift()?.())
    await act(async () => answers.shift()?.())
    await heard('b', undefined, 101)
    expect([listed().sort(), archived()]).toEqual([['a', 'b'], []])
    expect(vi.mocked(setSessionArchived).mock.calls).toEqual([
      ['b', true],
      ['b', false],
    ])
  })
})

describe('the archive', () => {
  it('lists what any device archived, the last one first, page by page', async () => {
    vi.mocked(listArchivedSessions)
      .mockResolvedValueOnce({
        sessions: [session('new', 30), session('mid', 20)],
        end: 'next',
      })
      .mockResolvedValueOnce({ sessions: [session('old', 10)], end: null })
    await boot()
    expect([listed(), archived()]).toEqual([
      ['a', 'b'],
      ['new', 'mid'],
    ])
    expect(api.archivedConversations.hasMore).toBe(true)
    await act(async () => api.archivedConversations.load())
    expect(listArchivedSessions).toHaveBeenLastCalledWith('next')
    expect(archived()).toEqual(['new', 'mid', 'old'])
    expect(api.archivedConversations.hasMore).toBe(false)
    // Another device files one more, and takes one out.
    vi.mocked(listSessions).mockResolvedValue([session('b'), session('mid')])
    await heard('a', 40, 40)
    await heard('mid', undefined, 41)
    expect(archived()).toEqual(['a', 'new', 'old'])
    expect(listed()).toContain('mid')
  })

  it('takes in one this tab did not hold, and what stood below it', async () => {
    const below = (id: string, parent: string) => ({
      ...session(id),
      metadata: {
        parent_session_id: parent,
        root_session_id: 'far',
        spawned_by: 'x',
      },
    })
    vi.mocked(listSessions).mockResolvedValue([
      session('a'),
      below('sub', 'far'),
      below('deeper', 'not held'),
    ])
    await boot()
    expect(listed()).toEqual(['a', 'sub', 'deeper'])
    vi.mocked(getSession).mockImplementation(async (id) => session(id, 50))
    await heard('far', 50, 50)
    await act(async () => {})
    expect([listed(), archived()]).toEqual([['a'], ['far']])
    expect(api.archivedConversations.below.map((c) => c.id)).toEqual([
      'sub',
      'deeper',
    ])
  })

  it('opens an archived chat where the others open', async () => {
    vi.mocked(listArchivedSessions).mockResolvedValue({
      sessions: [session('old', 10)],
      end: null,
    })
    await boot()
    await act(async () => api.select('old'))
    expect(api.active?.id).toBe('old')
    expect(listed()).toEqual(['a', 'b'])
  })

  it('says so when it cannot be read, and reads it again when asked', async () => {
    vi.mocked(listArchivedSessions).mockRejectedValueOnce(new Error('offline'))
    await boot()
    expect(api.archivedConversations.failed).toBe(true)
    expect(listed()).toEqual(['a', 'b'])
    vi.mocked(listArchivedSessions).mockResolvedValue({
      sessions: [session('old', 10)],
      end: null,
    })
    await act(async () => api.archivedConversations.load())
    expect(api.archivedConversations.failed).toBe(false)
    expect(archived()).toEqual(['old'])
  })

  describe('after the connection came back', () => {
    let connect: (state: string) => void
    beforeEach(() => {
      vi.mocked(getIiiClient).mockResolvedValue({
        addConnectionStateListener: (listener: typeof connect) => {
          connect = listener
          listener('connected')
          return () => {}
        },
      } as never)
    })
    const reconnect = async () => {
      vi.mocked(getSession).mockClear()
      await act(async () => connect('reconnecting'))
      await act(async () => connect('connected'))
      await act(async () => {})
    }
    const page = (...sessions: SessionMeta[]) => ({ sessions, end: null })
    const readAlone = () => vi.mocked(getSession).mock.calls.map(([id]) => id)

    it('asks by itself only about the chat the page no longer has', async () => {
      const [x, y, z] = [session('x', 3), session('y', 2), session('z', 1)]
      vi.mocked(listArchivedSessions).mockResolvedValue(page(x, y, z))
      await boot()
      await reconnect()
      expect(readAlone()).toEqual([])
      vi.mocked(listArchivedSessions).mockResolvedValue(page(x, z))
      await reconnect()
      expect(readAlone()).toEqual(['y'])
      expect([archived(), listed()]).toEqual([
        ['x', 'z'],
        expect.arrayContaining(['y']),
      ])
    })

    it('starts from the top again when that could not be read', async () => {
      vi.mocked(listArchivedSessions).mockResolvedValue({
        sessions: [session('old', 10)],
        end: 'next',
      })
      await boot()
      vi.mocked(listArchivedSessions).mockRejectedValueOnce(new Error('off'))
      await reconnect()
      expect(api.archivedConversations.failed).toBe(true)
      await act(async () => api.archivedConversations.load())
      expect(listArchivedSessions).toHaveBeenLastCalledWith(undefined)
    })

    it('takes the newer of two reads', async () => {
      const answers: ((read: ReturnType<typeof page>) => void)[] = []
      vi.mocked(listArchivedSessions).mockImplementation(
        () => new Promise((resolve) => answers.push(resolve)),
      )
      await boot()
      await reconnect()
      expect(answers).toHaveLength(2)
      await act(async () => answers[1](page(session('new', 2))))
      await act(async () => answers[0](page(session('stale', 1))))
      expect(archived()).toEqual(['new'])
    })
  })

  it('takes nothing from an engine that answers with every chat', async () => {
    vi.mocked(listArchivedSessions).mockResolvedValue({
      sessions: [session('a'), session('b')],
      end: null,
    })
    await boot()
    expect([listed(), archived()]).toEqual([['a', 'b'], []])
  })

  it('does not guess while the engine cannot be asked what it can do', async () => {
    await boot()
    setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: false })
    let result: unknown
    await act(async () => {
      result = await set('b', true)
    })
    expect(result).toEqual({ archived: false, error: expect.any(Error) })
    expect(setSessionArchived).not.toHaveBeenCalled()
  })

  it.each([true, false])(
    'lets no older wish go out after an undo (the engine has an archive: %j)',
    async (archive) => {
      await boot(archive)
      const known = { ...NO_CHAT_CAPABILITIES, loaded: true, archive }
      // The page has just opened: Archive waits for what the engine can do.
      setChatCapabilitiesForTests(NO_CHAT_CAPABILITIES)
      let say = () => {}
      vi.mocked(refreshChatCapabilities).mockReturnValueOnce(
        new Promise((resolve) => {
          say = () => resolve(known)
        }),
      )
      const older = set('b', true)
      setChatCapabilitiesForTests(known)
      let undone: unknown
      await act(async () => {
        undone = await set('b', false)
      })
      say()
      let answer: unknown
      await act(async () => {
        answer = await older
      })
      // Not `null`, which would file it in this browser after all.
      expect(answer).toEqual({ archived: false })
      expect(undone).toEqual(archive ? { archived: false } : null)
      expect(
        vi.mocked(setSessionArchived).mock.calls.every(([, to]) => !to),
      ).toBe(true)
      expect(listed()).toContain('b')
    },
  )

  it('asks an engine without one for nothing', async () => {
    await boot(false)
    let result: unknown
    await act(async () => {
      result = await set('b', true)
    })
    expect(result).toBeNull()
    expect(api.archivedConversations.available).toBe(false)
    expect(listArchivedSessions).not.toHaveBeenCalled()
    expect(setSessionArchived).not.toHaveBeenCalled()
    expect(listed()).toEqual(['a', 'b'])
  })
})
