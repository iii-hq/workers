// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { rowActivity } from '@/lib/chat-row-activity'
import { buildConversationTree } from '@/lib/conversation-tree'
import {
  FINISHED_UNSEEN_KEY,
  SCHEDULED_UNSEEN_PREFIX,
  useFinishedUnseen,
} from '@/lib/finished-unseen'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  setSessionMeta,
} from '@/lib/sessions/api'
import {
  type SessionDirectoryHandlers,
  subscribeSessionDirectory,
} from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import {
  __resetWorktreeClaimsForTests,
  recordConsoleClaim,
} from '@/lib/worktree-claims'
import { releaseWorktree } from '@/lib/worktrees'
import {
  type ConversationsApi,
  useConversationOpener,
  useConversations,
} from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  setSessionMeta: vi.fn(),
  patchSessionMeta: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(),
  subscribeSessionTranscript: () => () => {},
}))
vi.mock('@/lib/worktrees', async (original) => ({
  ...(await original<typeof import('@/lib/worktrees')>()),
  releaseWorktree: vi.fn(),
}))

const OLD_MODEL = 'anthropic::claude-opus-5-5'
const NEW_MODEL = 'openai-codex::codex/gpt-6-astra'
const meta: SessionMeta = {
  session_id: 'saved-chat',
  title: 'Saved chat',
  description: '',
  status: 'done',
  metadata: { model: OLD_MODEL, thinking_level: 'xhigh' },
  created_at: 1,
  updated_at: 2,
  message_count: 1,
}
const id = meta.session_id
let api: ConversationsApi
let root: Root
let host: HTMLDivElement
let handlers: SessionDirectoryHandlers

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

function lastMetadata() {
  return vi.mocked(setSessionMeta).mock.lastCall?.[0].metadata
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(subscribeSessionDirectory).mockImplementation(
    (_client, callbacks) => {
      handlers = callbacks
      return () => {}
    },
  )
  vi.mocked(listSessions).mockResolvedValue([meta])
  vi.mocked(getSession).mockResolvedValue(meta)
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionMeta).mockResolvedValue({ meta })
  await act(async () => root.render(<Probe />))
  expect(api.conversations.some((c) => c.id === id && !c.draft)).toBe(true)
  expect(setSessionMeta).not.toHaveBeenCalled()
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('session metadata writes', () => {
  // "Continue in Work" on the limit card: the account alone, never the
  // conversation's other fields from a stale draft, never through set-meta.
  it("pins a conversation's Claude Code account with a patch of that key alone", async () => {
    vi.mocked(patchSessionMeta).mockResolvedValue(undefined as never)
    await act(() => api.setClaudeAccount(id, 'default'))
    expect(patchSessionMeta).toHaveBeenCalledExactlyOnceWith({
      session_id: id,
      set: { claude_account: 'default' },
    })
    expect(setSessionMeta).not.toHaveBeenCalled()
    const conv = () => api.conversations.find((c) => c.id === id)
    expect(conv()?.sessionMetadata?.claude_account).toBe('default')
    expect(conv()?.title).toBe('Saved chat')

    await act(() => api.setClaudeAccount(id, null))
    expect(patchSessionMeta).toHaveBeenLastCalledWith({
      session_id: id,
      unset: ['claude_account'],
    })
    expect(conv()?.sessionMetadata).not.toHaveProperty('claude_account')

    // A refused patch puts the local value back and says why.
    vi.mocked(patchSessionMeta).mockRejectedValueOnce(new Error('refused'))
    await act(() =>
      expect(api.setClaudeAccount(id, 'personal')).rejects.toThrow('refused'),
    )
    expect(conv()?.sessionMetadata).not.toHaveProperty('claude_account')
    expect(setSessionMeta).not.toHaveBeenCalled()
  })

  // ModelPicker.selectModel: onChange(next), then onThinkingLevelChange.
  it('sends a model pick and its effort as one write', async () => {
    await act(async () => {
      api.setModel(id, NEW_MODEL)
      api.setThinkingLevel(id, 'low')
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(setSessionMeta).toHaveBeenCalledWith({
      session_id: id,
      metadata: expect.objectContaining({
        model: NEW_MODEL,
        thinking_level: 'low',
      }),
    })
  })

  it('keeps the new model when the pick resets the effort to default', async () => {
    await act(async () => {
      api.setModel(id, NEW_MODEL)
      api.setThinkingLevel(id, 'default')
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(lastMetadata()).toMatchObject({ model: NEW_MODEL })
    expect(lastMetadata()).not.toHaveProperty('thinking_level')
    expect(api.conversations.find((c) => c.id === id)?.model).toBe(NEW_MODEL)
  })

  // The live failure: the echo of a stale write put the old model back, and
  // the next send used it.
  it('keeps the pick after the server echoes the write', async () => {
    vi.mocked(setSessionMeta).mockImplementation(async (input) => {
      handlers.onMetaUpdated?.({
        session_id: input.session_id,
        title: meta.title,
        description: '',
        metadata: input.metadata,
        timestamp: 10,
      })
      return { meta }
    })
    await act(async () => {
      api.setModel(id, NEW_MODEL)
      api.setThinkingLevel(id, 'default')
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalled())
    await act(async () => {})
    // The clock proves the echo landed; the pick alone would pass otherwise.
    expect(api.conversations.find((c) => c.id === id)).toMatchObject({
      model: NEW_MODEL,
      thinkingLevel: 'default',
      serverMetadataUpdatedAt: 10,
    })
  })

  it('keeps a worker control key set in the same tick as a model pick', async () => {
    await act(async () => {
      api.setSessionMetadata(id, { judge_provider: 'semif' })
      api.setModel(id, NEW_MODEL)
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(lastMetadata()).toMatchObject({
      judge_provider: 'semif',
      model: NEW_MODEL,
    })
  })

  it('carries a rename and a model pick of the same tick in one write', async () => {
    await act(async () => {
      api.rename(id, '  Renamed  ')
      api.setModel(id, NEW_MODEL)
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(setSessionMeta).toHaveBeenCalledWith({
      session_id: id,
      title: 'Renamed',
      metadata: expect.objectContaining({
        model: NEW_MODEL,
        title_manual: true,
      }),
    })
  })

  it('builds on earlier edits when called through an older render', async () => {
    const earlier = api
    await act(async () => api.setModel(id, NEW_MODEL))
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    await act(async () => earlier.setMemoryBank(id, 'notes'))
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(2))
    expect(lastMetadata()).toMatchObject({
      model: NEW_MODEL,
      memory_bank: 'notes',
    })
  })

  it('keeps a local draft off the wire', async () => {
    const draftId = api.conversations.find((c) => c.draft)?.id ?? ''
    expect(draftId).not.toBe('')
    await act(async () => {
      api.setModel(draftId, NEW_MODEL)
      api.setModel(id, NEW_MODEL)
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(vi.mocked(setSessionMeta).mock.calls[0]?.[0].session_id).toBe(id)
  })
})

describe('the time of a conversation is its session updated_at (D50)', () => {
  const time = () => api.conversations.find((c) => c.id === id)?.updatedAt
  const projectEvent = (projectId: string, timestamp: number) =>
    handlers.onMetaUpdated?.({
      session_id: id,
      title: meta.title,
      description: '',
      metadata: { ...meta.metadata, project_id: projectId },
      timestamp,
    })

  const reads = () =>
    vi.mocked(getSession).mock.calls.filter(([s]) => s === id).length

  it('keeps the age and the place when a move keeps updated_at', async () => {
    expect(time()).toBe(2)
    const before = reads()
    // Move to project, then No project: patch-meta touch:false, the event
    // arrives now, the session's updated_at stays 2.
    await act(async () => projectEvent('prj_acme', 1_795_463_536_081))
    await act(async () => projectEvent('none', 1_795_463_536_090))
    expect(api.conversations.find((c) => c.id === id)?.projectId).toBe('none')
    expect(time()).toBe(2)
    // One read for the burst.
    await vi.waitFor(() => expect(reads()).toBe(before + 1))
    await new Promise((resolve) => setTimeout(resolve, 400))
    expect(reads()).toBe(before + 1)
    expect(time()).toBe(2)
  })

  it('takes a newer updated_at from the read, not from the event', async () => {
    vi.mocked(getSession).mockResolvedValue({ ...meta, updated_at: 40 })
    await act(async () => projectEvent('prj_acme', 99))
    expect(time()).toBe(2)
    await vi.waitFor(() => expect(time()).toBe(40))
  })
})

describe('a scheduled check in the chat list', () => {
  const finish = (at: number) => `${SCHEDULED_UNSEEN_PREFIX}${id}:${at}`
  const schedule = { source: 'reports' }
  const initial: SessionMeta = {
    ...meta,
    kind: 'automation',
    metadata: schedule,
  }
  const quiet = { ...schedule, quiet_turn: { previous: 2, through: 30 } }
  const finished = { ...initial, metadata: quiet, updated_at: 30 }
  const other = { ...meta, session_id: 'other', updated_at: 10 }
  const away = new Set<string>()

  function List({ open = false }: { open?: boolean }) {
    api = useConversations(undefined, false, true)
    const rows = api.conversations.filter((c) => !c.draft)
    const unread = useFinishedUnseen(rows, open ? new Set([id]) : away)
    const chat = rows.find((c) => c.id === id)
    if (!chat) return null
    const order = buildConversationTree(rows).map((n) => n.conversation.id)
    const activity = rowActivity(chat, { finishedUnseen: unread.has(id) })
    return <div>{[...order, chat.updatedAt, activity].join(' ')}</div>
  }

  async function load(chat: SessionMeta) {
    await act(async () => root.unmount())
    vi.mocked(listSessions).mockResolvedValue([chat, other])
    vi.mocked(getSession).mockResolvedValue(chat)
    root = createRoot(host)
    await act(async () => root.render(<List />))
  }

  const status = (next: 'working' | 'done', timestamp: number) =>
    act(async () =>
      handlers.onStatusChanged?.({
        session_id: id,
        status: next,
        previous_status: next === 'working' ? 'done' : 'working',
        timestamp,
      }),
    )
  const patch = (metadata: Record<string, unknown>, timestamp: number) =>
    act(async () => handlers.onMetaUpdated?.({ ...meta, metadata, timestamp }))

  it('keeps its place without Done, also on a second device', async () => {
    await load(initial)
    const before = host.textContent
    expect(before).toBe(`other ${id} 2 idle`)
    await status('working', 20)
    expect(host.textContent).toContain('thinking')
    await status('done', 30)
    await patch(quiet, 35)
    expect(host.textContent).toBe(before)
    expect(api.conversationRecords.find((c) => c.id === id)?.updatedAt).toBe(30)
    localStorage.clear()
    await load(finished)
    expect(host.textContent).toBe(before)
  })

  it('keeps a different finish unread across a write and reload', async () => {
    await load(initial)
    await status('working', 20)
    await status('done', 30)
    expect(localStorage.getItem(finish(30))).toBe('1')
    const metadata = { ...schedule, quiet_turn: { previous: 2, through: 31 } }
    const snapshot = { ...finished, updated_at: 31, metadata }
    vi.mocked(getSession).mockResolvedValue(snapshot)
    const calls = vi.mocked(getSession).mock.calls.length
    await patch(schedule, 31)
    await patch(metadata, 35)
    expect(host.textContent).toBe(`${id} other 30 finished`)
    expect(localStorage.getItem(finish(30))).toBe('1')
    await vi.waitFor(() =>
      expect(api.conversationRecords.find((c) => c.id === id)?.updatedAt).toBe(
        31,
      ),
    )
    expect(getSession).toHaveBeenCalledTimes(calls + 1)
    const live = host.textContent
    expect(live).toBe(`other ${id} 2 finished`)
    await load(snapshot)
    expect(host.textContent).toBe(live)
  })

  it('a later write moves the row without a status change', async () => {
    await load(finished)
    expect(host.textContent).toBe(`other ${id} 2 idle`)
    vi.mocked(getSession).mockResolvedValue({ ...finished, updated_at: 40 })
    await patch(quiet, 40)
    await vi.waitFor(() => expect(host.textContent).toBe(`${id} other 40 idle`))
  })

  it('removes a new mark even when reloaded before cron answered', async () => {
    await load(initial)
    await status('working', 20)
    await status('done', 30)
    await load(finished)
    expect(host.textContent).toBe(`other ${id} 2 idle`)
    expect(localStorage.getItem(finish(30))).toBeNull()
  })

  it('keeps a question visible after a check and reload', async () => {
    const metadata = {
      ...schedule,
      quiet_turn: { ...quiet.quiet_turn, awaiting_answer: true },
    }
    await load({ ...initial, status_reason: 'awaiting answer' })
    expect(host.textContent).toBe(`other ${id} 2 question`)
    await status('working', 20)
    await status('done', 30)
    await patch(metadata, 35)
    expect(host.textContent).toBe(`${id} other 30 question`)
    await load({ ...finished, metadata })
    expect(host.textContent).toBe(`${id} other 30 question`)
    await status('working', 40)
    await status('done', 50)
    expect(host.textContent).toBe(`${id} other 50 finished`)
  })

  it('ignores a late unread mark from a tab missing the verdict', async () => {
    await load(finished)
    localStorage.setItem(finish(30), '1')
    await act(async () => {
      window.dispatchEvent(new StorageEvent('storage', { key: finish(30) }))
    })
    expect(host.textContent).toBe(`other ${id} 2 idle`)
    expect(localStorage.getItem(finish(30))).toBeNull()
  })

  it('keeps unread answers across reloads until opened', async () => {
    localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify([id]))
    await load(initial)
    expect(host.textContent).toBe(`other ${id} 2 finished`)
    await status('working', 20)
    await load(finished)
    expect(host.textContent).toBe(`other ${id} 2 finished`)
    await act(async () => root.render(<List open />))
    expect(host.textContent).toBe(`other ${id} 2 idle`)
  })

  it('keeps a finding unread through the next quiet finish', async () => {
    await load(initial)
    await status('working', 20)
    await status('done', 30)
    expect(host.textContent).toBe(`${id} other 30 finished`)
    await status('working', 40)
    await patch({ ...schedule, quiet_turn: { previous: 30, through: 50 } }, 55)
    await status('done', 50)
    expect(host.textContent).toBe(`${id} other 30 finished`)
  })

  it('ignores missing, invalid and late marks on a finding', async () => {
    await load(initial)
    await status('working', 20)
    await status('done', 30)
    expect(host.textContent).toBe(`${id} other 30 finished`)
    await patch({ ...schedule, quiet_turn: { previous: '2', through: 30 } }, 35)
    expect(host.textContent).toBe(`${id} other 30 finished`)
    await act(async () => root.render(<List open />))
    await act(async () => root.render(<List />))
    expect(localStorage.getItem(finish(30))).toBeNull()
    await status('working', 40)
    await status('done', 50)
    expect(localStorage.getItem(finish(50))).toBe('1')
    await patch(quiet, 55)
    expect(localStorage.getItem(finish(50))).toBe('1')
    expect(host.textContent).toBe(`${id} other 50 finished`)
  })
})

describe('working directory moved by the harness', () => {
  const workingDir = () =>
    api.conversations.find((c) => c.id === id)?.workingDir
  const moved = (movedFrom: string, timestamp: number) =>
    handlers.onMetaUpdated?.({
      session_id: id,
      title: meta.title,
      description: '',
      metadata: { fs_scope: { root: '/repo.feat', moved_from: movedFrom } },
      timestamp,
    })

  it('follows the move without writing it back and releases the old claim', async () => {
    // The chat shows /repo, the folder the move starts from.
    await act(async () => root.unmount())
    localStorage.clear()
    const rooted = {
      ...meta,
      metadata: { ...meta.metadata, fs_scope: { root: '/repo' } },
    }
    vi.mocked(listSessions).mockResolvedValue([rooted])
    vi.mocked(getSession).mockResolvedValue(rooted)
    root = createRoot(host)
    await act(async () => root.render(<Probe />))
    expect(workingDir()).toBe('/repo')
    __resetWorktreeClaimsForTests()
    recordConsoleClaim(id, { worktreeId: 'wt-1', path: '/repo' })

    // A move from a folder this chat does not show is ignored.
    await act(async () => moved('/other', 10))
    expect(workingDir()).toBe('/repo')
    expect(releaseWorktree).not.toHaveBeenCalled()

    await act(async () => moved('/repo', 11))
    expect(workingDir()).toBe('/repo.feat')
    expect(releaseWorktree).toHaveBeenCalledWith('wt-1', id)
    expect(setSessionMeta).not.toHaveBeenCalled()
  })

  it('keeps the moved folder when a metadata edit lands before render', async () => {
    await act(async () => root.unmount())
    localStorage.clear()
    const rooted = {
      ...meta,
      metadata: { ...meta.metadata, fs_scope: { root: '/repo' } },
    }
    vi.mocked(listSessions).mockResolvedValue([rooted])
    vi.mocked(getSession).mockResolvedValue(rooted)
    root = createRoot(host)
    await act(async () => root.render(<Probe />))

    // A non-click editor (a worker control) writes in the same task as the move.
    await act(async () => {
      moved('/repo', 11)
      api.setSessionMetadata(id, { judge_provider: 'semif' })
    })
    await vi.waitFor(() => expect(setSessionMeta).toHaveBeenCalledTimes(1))
    expect(lastMetadata()).toMatchObject({ fs_scope: { root: '/repo.feat' } })
  })
})

describe('archived conversations leave the sidebar (chat-archive §7)', () => {
  const listed = (sessionId: string) =>
    api.conversations.some((c) => c.id === sessionId && !c.draft)
  /** What a pinned panel reads: the record, listed or not. */
  const held = (sessionId: string) =>
    api.conversationRecords.some((c) => c.id === sessionId && !c.draft)
  const sub: SessionMeta = {
    ...meta,
    session_id: 'saved-chat-sub',
    title: 'Lint pass',
    metadata: {
      parent_session_id: id,
      root_session_id: id,
      spawned_by: 'agent',
      depth: 1,
    },
  }
  const side: SessionMeta = {
    ...meta,
    session_id: 'saved-chat-side',
    title: 'Quick question',
    metadata: { side_chat_of: id },
  }
  const archivedMeta: SessionMeta = {
    ...meta,
    metadata: { ...meta.metadata, archived_at: 1_795_000_000_000 },
  }
  const metaEvent = (
    sessionId: string,
    metadata: Record<string, unknown>,
    timestamp: number,
  ) =>
    handlers.onMetaUpdated?.({
      session_id: sessionId,
      title: meta.title,
      description: '',
      metadata,
      timestamp,
    })
  const archiveEvent = (timestamp: number) =>
    metaEvent(id, archivedMeta.metadata ?? {}, timestamp)
  const unarchiveEvent = (timestamp: number) =>
    metaEvent(id, meta.metadata ?? {}, timestamp)
  const reads = (sessionId: string) =>
    vi.mocked(getSession).mock.calls.filter(([s]) => s === sessionId).length
  /** getSession answers from this table; anything else does not exist. */
  const sessionsById = (metas: SessionMeta[]) =>
    vi
      .mocked(getSession)
      .mockImplementation(
        async (sessionId) =>
          metas.find((m) => m.session_id === sessionId) ?? null,
      )

  async function remountWith(metas: SessionMeta[]) {
    await act(async () => root.unmount())
    localStorage.clear()
    vi.mocked(listSessions).mockResolvedValue(metas)
    root = createRoot(host)
    await act(async () => root.render(<Probe />))
  }

  it('drops an archived conversation with its sub-agents and side chats, without reading it', async () => {
    await remountWith([meta, sub, side])
    expect(listed(sub.session_id)).toBe(true)
    expect(listed(side.session_id)).toBe(true)
    const before = vi.mocked(getSession).mock.calls.length
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(id)).toBe(false)
    expect(listed(sub.session_id)).toBe(false)
    expect(listed(side.session_id)).toBe(false)
    // PR review (CodeRabbit 4924155936): the records stay for a panel.
    expect(held(id)).toBe(true)
    expect(held(sub.session_id)).toBe(true)
    expect(vi.mocked(getSession).mock.calls.length).toBe(before)
    expect(setSessionMeta).not.toHaveBeenCalled()
  })

  it('keeps an archived conversation readable for a panel that asks for it, off the sidebar', async () => {
    const old: SessionMeta = {
      ...meta,
      session_id: 'old-root',
      title: 'Archived long ago',
      metadata: { archived_at: 1_790_000_000_000 },
    }
    sessionsById([meta, old])
    let release = () => {}
    await act(async () => {
      release = api.watchConversation(old.session_id)
    })
    await vi.waitFor(() => expect(held(old.session_id)).toBe(true))
    expect(listed(old.session_id)).toBe(false)
    expect(api.missingConversationIds.has(old.session_id)).toBe(false)
    release()
  })

  // Review F, PR review (CodeRabbit 4924155948): the tree comes back with
  // its root, the sessions it showed by id, whatever the list's page holds.
  it('brings an unarchived conversation back with its tree', async () => {
    await remountWith([meta, sub, side])
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(sub.session_id)).toBe(false)
    sessionsById([meta, sub, side])
    // The side chat fell past the first page meanwhile.
    vi.mocked(listSessions).mockResolvedValue([meta, sub])
    await act(async () => unarchiveEvent(1_795_000_000_500))
    await vi.waitFor(() => {
      expect(listed(id)).toBe(true)
      expect(listed(sub.session_id)).toBe(true)
      expect(listed(side.session_id)).toBe(true)
    })
    // And a list that fails brings no less back.
    await act(async () => archiveEvent(1_795_000_001_000))
    vi.mocked(listSessions).mockRejectedValue(new Error('offline'))
    await act(async () => unarchiveEvent(1_795_000_001_500))
    expect(listed(id)).toBe(true)
    expect(listed(side.session_id)).toBe(true)
  })

  // Review G: unordered delivery, the row listed or not.
  it('ignores an archive older than the unarchive it already applied', async () => {
    await act(async () => archiveEvent(1_795_000_000_000))
    vi.mocked(getSession).mockResolvedValue(meta)
    await act(async () => unarchiveEvent(1_795_000_000_500))
    await vi.waitFor(() => expect(listed(id)).toBe(true))
    // The Undo's first archive, delivered last.
    await act(async () => archiveEvent(1_795_000_000_200))
    expect(listed(id)).toBe(true)
  })

  it('ignores an archive older than the unarchive the row shows', async () => {
    // Undo: the unarchive's event is delivered before the archive's.
    await act(async () => unarchiveEvent(1_795_000_000_500))
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(id)).toBe(true)
  })

  it('ignores an unarchive older than the archive of a conversation it never listed', async () => {
    const old = 'old-root'
    sessionsById([{ ...meta, session_id: old, metadata: {} }])
    await act(async () =>
      metaEvent(old, { archived_at: 1_795_000_000_000 }, 2_000),
    )
    await act(async () => metaEvent(old, {}, 1_000))
    await act(async () => {})
    expect(reads(old)).toBe(0)
    expect(listed(old)).toBe(false)
  })

  // Review E: no event brings a session of an archived conversation back.
  it('keeps the sub-agents of an archived conversation out, whatever event names them', async () => {
    await remountWith([meta, sub])
    await act(async () => archiveEvent(1_795_000_000_000))
    const spawned: SessionMeta = {
      ...sub,
      session_id: 'saved-chat-sub-2',
      metadata: { ...sub.metadata },
    }
    sessionsById([archivedMeta, sub, spawned])
    // A sub-agent the archived conversation's turn spawns after the archive.
    await act(async () =>
      handlers.onCreated?.({
        session_id: spawned.session_id,
        title: spawned.title,
        status: 'working',
        created_at: 1_795_000_000_100,
      } as never),
    )
    await vi.waitFor(() => expect(reads(spawned.session_id)).toBe(1))
    await act(async () => {})
    expect(listed(spawned.session_id)).toBe(false)
    // A late status change of a listed-then-dropped sub-agent: no read.
    const before = reads(sub.session_id)
    await act(async () =>
      handlers.onStatusChanged?.({
        session_id: sub.session_id,
        status: 'done',
        previous_status: 'working',
        timestamp: 1_795_000_000_200,
      }),
    )
    // A meta update of a child that names its parent: no read either.
    await act(async () =>
      metaEvent('saved-chat-side-2', { side_chat_of: id }, 1_795_000_000_300),
    )
    await act(async () => {})
    expect(reads(sub.session_id)).toBe(before)
    expect(reads('saved-chat-side-2')).toBe(0)
    expect(listed(sub.session_id)).toBe(false)
    expect(listed('saved-chat-side-2')).toBe(false)
  })

  it('reads up an unlisted parent: a conversation archived before this page loaded stays out', async () => {
    const archivedRoot: SessionMeta = {
      ...meta,
      session_id: 'arch-root',
      metadata: { archived_at: 1_790_000_000_000 },
    }
    const child: SessionMeta = {
      ...meta,
      session_id: 'arch-sub',
      metadata: { parent_session_id: 'arch-root', spawned_by: 'agent' },
    }
    sessionsById([meta, archivedRoot, child])
    await act(async () =>
      handlers.onStatusChanged?.({
        session_id: child.session_id,
        status: 'done',
        previous_status: 'working',
        timestamp: 1_795_000_000_100,
      }),
    )
    await vi.waitFor(() => expect(reads('arch-root')).toBe(1))
    await act(async () => {})
    expect(listed(child.session_id)).toBe(false)
    expect(listed('arch-root')).toBe(false)
  })

  it('never lists an archived meta another event asked for', async () => {
    const old: SessionMeta = {
      ...meta,
      session_id: 'old-root',
      metadata: { archived_at: 1_790_000_000_000 },
    }
    sessionsById([meta, old])
    await act(async () =>
      handlers.onStatusChanged?.({
        session_id: old.session_id,
        status: 'done',
        previous_status: 'working',
        timestamp: 1_795_000_000_100,
      }),
    )
    await vi.waitFor(() => expect(reads(old.session_id)).toBe(1))
    await act(async () => {})
    expect(listed(old.session_id)).toBe(false)
  })

  // Review I: archived elsewhere while open here.
  it('moves the active chat off a conversation archived elsewhere', async () => {
    const other: SessionMeta = {
      ...meta,
      session_id: 'other-chat',
      title: 'Other',
    }
    await remountWith([meta, other])
    await act(async () => api.select(id))
    expect(api.active?.id).toBe(id)
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(id)).toBe(false)
    expect(api.active?.id).not.toBe(id)
    expect(api.missingConversationIds.has(id)).toBe(false)
  })

  // Review H: a list read in flight while the conversation is archived.
  it('keeps a list read that started before the archive from re-adding its tree', async () => {
    await remountWith([meta, sub])
    let answer: (metas: SessionMeta[]) => void = () => {}
    vi.mocked(listSessions).mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    await act(async () => api.retryConversations())
    await act(async () => archiveEvent(1_795_000_000_000))
    await act(async () => answer([meta, sub]))
    expect(listed(id)).toBe(false)
    expect(listed(sub.session_id)).toBe(false)
  })
  // PR review (CodeRabbit 4923816882): an unarchive missed while offline.
  it('brings back with its tree a conversation a reconnect list shows active again', async () => {
    await remountWith([meta, sub])
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(id)).toBe(false)
    // Unarchived elsewhere while this tab was offline: no event here.
    vi.mocked(listSessions).mockResolvedValue([meta, sub])
    sessionsById([meta, sub])
    await act(async () => api.retryConversations())
    await vi.waitFor(() => {
      expect(listed(id)).toBe(true)
      expect(listed(sub.session_id)).toBe(true)
    })
  })

  // PR review (CodeRabbit 4923816893): an archive missed while offline.
  it('reads the cached roots a reconnect page left out and drops those archived meanwhile', async () => {
    const older: SessionMeta = {
      ...meta,
      session_id: 'older-chat',
      title: 'Past the page',
      updated_at: 1,
    }
    await remountWith([meta, sub, older])
    // The page omits both: one archived elsewhere, one past its end.
    vi.mocked(listSessions).mockResolvedValue([])
    sessionsById([archivedMeta, sub, older])
    await act(async () => api.retryConversations())
    await vi.waitFor(() => {
      expect(reads(id)).toBeGreaterThan(0)
      expect(reads(older.session_id)).toBeGreaterThan(0)
    })
    await act(async () => {})
    expect(listed(id)).toBe(false)
    expect(listed(sub.session_id)).toBe(false)
    expect(listed(older.session_id)).toBe(true)
    expect(held(id)).toBe(true)
  })

  // PR review (CodeRabbit 4924071837, on 4923816893): past 50 omitted rows,
  // each reconnect reads the next batch.
  it('reads every omitted row over successive reconnects, 50 at a time', async () => {
    const roots: SessionMeta[] = Array.from({ length: 120 }, (_, i) => ({
      ...meta,
      session_id: `chat-${String(i).padStart(3, '0')}`,
      metadata: {},
    }))
    await remountWith(roots)
    vi.mocked(listSessions).mockResolvedValue([])
    sessionsById(roots)
    const readIds = () =>
      new Set(vi.mocked(getSession).mock.calls.map(([sessionId]) => sessionId))
    vi.mocked(getSession).mockClear()
    for (let pass = 1; pass <= 3; pass++) {
      await act(async () => api.retryConversations())
      await vi.waitFor(() =>
        expect(readIds().size).toBe(Math.min(120, pass * 50)),
      )
    }
    expect(roots.every((root) => listed(root.session_id))).toBe(true)
  })

  // PR review (CodeRabbit 4924155908): an unarchive missed while offline,
  // of a root this client does not hold and the page does not return.
  it('reads a remembered archived root the page leaves out, and shows it only when the read says active', async () => {
    const old = 'old-root'
    sessionsById([meta])
    await act(async () =>
      metaEvent(old, { archived_at: 1_795_000_000_000 }, 1_795_000_000_000),
    )
    expect(held(old)).toBe(false)
    vi.mocked(listSessions).mockResolvedValue([meta])
    vi.mocked(getSession).mockImplementation(async (sessionId) =>
      sessionId === old ? Promise.reject(new Error('timeout')) : meta,
    )
    await act(async () => api.retryConversations())
    await vi.waitFor(() => expect(reads(old)).toBeGreaterThan(0))
    await act(async () => {})
    expect(listed(old)).toBe(false)
    sessionsById([meta, { ...meta, session_id: old, metadata: {} }])
    await act(async () => api.retryConversations())
    await vi.waitFor(() => expect(listed(old)).toBe(true))
  })

  // PR review (CodeRabbit 4924155918): a redelivered archive is no news.
  it('lets a reconnect list bring a conversation back despite a redelivered archive, not a new one', async () => {
    await remountWith([meta, sub])
    await act(async () => archiveEvent(1_795_000_000_000))
    let answer: (metas: SessionMeta[]) => void = () => {}
    vi.mocked(listSessions).mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    sessionsById([meta, sub])
    await act(async () => api.retryConversations())
    await act(async () => archiveEvent(1_795_000_000_000))
    await act(async () => answer([meta, sub]))
    await vi.waitFor(() => {
      expect(listed(id)).toBe(true)
      expect(listed(sub.session_id)).toBe(true)
    })
    // A new archive while the list is in flight wins over the list.
    sessionsById([archivedMeta, sub])
    await act(async () => api.retryConversations())
    await act(async () => archiveEvent(1_795_000_009_000))
    await act(async () => answer([meta, sub]))
    await act(async () => {})
    expect(listed(id)).toBe(false)
  })

  // PR review (CodeRabbit 4924155926): a grandchild whose parent this client
  // does not hold leaves with its conversation.
  it('hides a grandchild whose parent is not held, by root_session_id', async () => {
    const grandchild: SessionMeta = {
      ...meta,
      session_id: 'saved-chat-grandchild',
      metadata: {
        parent_session_id: 'saved-chat-uncached-sub',
        root_session_id: id,
        spawned_by: 'agent',
      },
    }
    await remountWith([meta, grandchild])
    expect(listed(grandchild.session_id)).toBe(true)
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(grandchild.session_id)).toBe(false)
    expect(held(grandchild.session_id)).toBe(true)
  })

  // PR review (CodeRabbit 4923816922): an archive and an unarchive in one
  // millisecond carry the same time, so a read decides.
  it('settles an archive and an unarchive of the same millisecond with a read', async () => {
    await remountWith([meta, sub])
    const at = 1_795_000_000_000
    // The unarchive delivered first, then the archive committed before it.
    vi.mocked(getSession).mockResolvedValue(meta)
    await act(async () => unarchiveEvent(at))
    await act(async () => archiveEvent(at))
    await vi.waitFor(() => expect(reads(id)).toBe(1))
    await act(async () => {})
    expect(listed(id)).toBe(true)
    expect(listed(sub.session_id)).toBe(true)

    // The other way round: the archive applied, then the unarchive of its
    // millisecond, and the read says the conversation is active.
    await act(async () => archiveEvent(at + 1))
    expect(listed(id)).toBe(false)
    sessionsById([meta, sub])
    vi.mocked(listSessions).mockResolvedValue([meta, sub])
    await act(async () => unarchiveEvent(at + 1))
    await vi.waitFor(() => {
      expect(listed(id)).toBe(true)
      expect(listed(sub.session_id)).toBe(true)
    })

    // And when the read says archived, it stays out.
    await act(async () => archiveEvent(at + 2))
    sessionsById([archivedMeta, sub])
    const before = reads(id)
    await act(async () => unarchiveEvent(at + 2))
    await vi.waitFor(() => expect(reads(id)).toBe(before + 1))
    await act(async () => {})
    expect(listed(id)).toBe(false)
  })

  // PR review (CodeRabbit 4924192089, on 4923816922): a tie's read that
  // another event of the same millisecond overtakes is dropped.
  it('drops a tie read overtaken by another event of the same millisecond', async () => {
    await remountWith([meta, sub])
    const at = 1_795_000_000_000
    const answers: Array<(meta: SessionMeta) => void> = []
    vi.mocked(getSession).mockImplementation(
      () =>
        new Promise((resolve) => {
          answers.push(resolve)
        }),
    )
    await act(async () => unarchiveEvent(at))
    // Unarchive, archive, unarchive, all in one millisecond.
    await act(async () => archiveEvent(at))
    await act(async () => unarchiveEvent(at))
    expect(answers).toHaveLength(2)
    // The first read was served between the archive and the last unarchive.
    await act(async () => answers[0](archivedMeta))
    expect(listed(id)).toBe(true)
    await act(async () => answers[1](meta))
    expect(listed(id)).toBe(true)
    expect(listed(sub.session_id)).toBe(true)
  })

  // PR review (CodeRabbit 4924475650): a tie's read that fails is tried again.
  it('tries a failed tie read again until it settles the conversation', async () => {
    await remountWith([meta, sub])
    const at = 1_795_000_000_000
    await act(async () => archiveEvent(at))
    expect(listed(id)).toBe(false)
    let failures = 2
    vi.mocked(getSession).mockImplementation(async (sessionId) => {
      if (sessionId === id && failures > 0) {
        failures -= 1
        throw new Error('timeout')
      }
      return sessionId === id ? meta : sub
    })
    await act(async () => unarchiveEvent(at))
    await vi.waitFor(() => expect(listed(id)).toBe(true), { timeout: 3_000 })
    expect(reads(id)).toBe(3)
    expect(listed(sub.session_id)).toBe(true)
  })

  // PR review (CodeRabbit 4924475659): keeping a side chat of an archived
  // conversation makes it a conversation of its own, listed again.
  it('lists a side chat kept as its own conversation, and an older event does not hide it again', async () => {
    await remountWith([meta, side])
    await act(async () => archiveEvent(1_795_000_000_000))
    expect(listed(side.session_id)).toBe(false)
    await act(async () =>
      metaEvent(side.session_id, { kept: true }, 1_795_000_000_100),
    )
    expect(listed(side.session_id)).toBe(true)
    // The side chat's last event from before the keep, delivered late.
    await act(async () =>
      metaEvent(side.session_id, { side_chat_of: id }, 1_795_000_000_050),
    )
    expect(listed(side.session_id)).toBe(true)
  })

  // PR review (CodeRabbit 4924475664): a grandchild whose parent the page
  // leaves out comes back with its conversation.
  it('restores a grandchild the list page holds without its parent', async () => {
    await remountWith([meta])
    await act(async () => archiveEvent(1_795_000_000_000))
    const grandchild: SessionMeta = {
      ...meta,
      session_id: 'saved-chat-grandchild',
      metadata: {
        parent_session_id: 'saved-chat-old-sub',
        root_session_id: id,
        spawned_by: 'agent',
      },
    }
    vi.mocked(listSessions).mockResolvedValue([meta, grandchild])
    await act(async () => unarchiveEvent(1_795_000_000_500))
    await vi.waitFor(() => expect(listed(grandchild.session_id)).toBe(true))
  })

  // PR review (CodeRabbit 4924475672): a session deleted while the restore's
  // list was in flight stays deleted, even once a refresh cleared its
  // tombstone.
  it('does not let a restore list begun before a delete bring that session back', async () => {
    await remountWith([meta])
    await act(async () => archiveEvent(1_795_000_000_000))
    const child: SessionMeta = {
      ...sub,
      session_id: 'saved-chat-deleted-sub',
    }
    let answer: (metas: SessionMeta[]) => void = () => {}
    vi.mocked(listSessions)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = resolve
          }),
      )
      .mockResolvedValue([meta])
    await act(async () => unarchiveEvent(1_795_000_000_500))
    await act(async () =>
      handlers.onDeleted?.({
        session_id: child.session_id,
        timestamp: 1_795_000_000_600,
      }),
    )
    // A reconnect clears the tombstones of earlier refreshes.
    await act(async () => api.retryConversations())
    await act(async () => answer([meta, child]))
    await act(async () => {})
    expect(listed(id)).toBe(true)
    expect(held(child.session_id)).toBe(false)
  })
})

// PR review (CodeRabbit 4924475676): an @session link to an archived
// conversation opens it in a panel of its own.
describe('opening a conversation from a link (chat-archive §7)', () => {
  const openInPanel = vi.fn()
  let open: (sessionId: string) => void = () => {}
  function OpenerProbe() {
    api = useConversations(undefined, false, true)
    open = useConversationOpener({
      conversations: api.conversations,
      conversationRecords: api.conversationRecords,
      activeId: api.activeId,
      select: api.select,
      openInPanel,
    })
    return null
  }
  const other: SessionMeta = { ...meta, session_id: 'other-chat' }
  const archivedMeta: SessionMeta = {
    ...meta,
    metadata: { ...meta.metadata, archived_at: 1_795_000_000_000 },
  }

  beforeEach(async () => {
    openInPanel.mockClear()
    await act(async () => root.unmount())
    vi.mocked(listSessions).mockResolvedValue([meta, other])
    root = createRoot(host)
    await act(async () => root.render(<OpenerProbe />))
  })

  it('selects an active conversation, and opens an archived one by id', async () => {
    await act(async () => open(other.session_id))
    expect(api.activeId).toBe(other.session_id)
    expect(openInPanel).not.toHaveBeenCalled()

    await act(async () =>
      handlers.onMetaUpdated?.({
        session_id: id,
        title: meta.title,
        description: '',
        metadata: archivedMeta.metadata ?? {},
        timestamp: 1_795_000_000_000,
      }),
    )
    await act(async () => open(id))
    expect(openInPanel).toHaveBeenCalledWith(id)
    expect(api.activeId).toBe(other.session_id)
  })

  it('opens by id a conversation the read finds archived, and keeps the active chat', async () => {
    await act(async () => open(other.session_id))
    const old: SessionMeta = {
      ...meta,
      session_id: 'old-root',
      metadata: { archived_at: 1_790_000_000_000 },
    }
    vi.mocked(getSession).mockImplementation(async (sessionId) =>
      sessionId === old.session_id ? old : meta,
    )
    await act(async () => open(old.session_id))
    // The pane that follows the active chat watches what was selected.
    let release = () => {}
    await act(async () => {
      release = api.watchConversation(old.session_id)
    })
    await vi.waitFor(() =>
      expect(openInPanel).toHaveBeenCalledWith(old.session_id),
    )
    expect(api.activeId).toBe(other.session_id)
    release()
  })

  // PR review (CodeRabbit 4924719320): a newer selection wins over a link
  // whose read was still out.
  it('drops a link whose read finds it archived after another chat was selected', async () => {
    await act(async () => open(other.session_id))
    const old: SessionMeta = {
      ...meta,
      session_id: 'old-root',
      metadata: { archived_at: 1_790_000_000_000 },
    }
    let answer: (value: SessionMeta) => void = () => {}
    vi.mocked(getSession).mockImplementation((sessionId) =>
      sessionId === old.session_id
        ? new Promise((resolve) => {
            answer = resolve
          })
        : Promise.resolve(meta),
    )
    await act(async () => open(old.session_id))
    let release = () => {}
    await act(async () => {
      release = api.watchConversation(old.session_id)
    })
    // The operator picks another chat in the sidebar before the read answers.
    await act(async () => api.select(id))
    await act(async () => answer(old))
    await act(async () => {})
    expect(openInPanel).not.toHaveBeenCalled()
    expect(api.activeId).toBe(id)
    release()
  })
})
