// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  startNewChat: vi.fn(),
  startChatsTogether: vi.fn(),
  keepChatStart: vi.fn(),
  optionChanges: vi.fn<() => Promise<void> | null>(() => null),
  uploadAttachments: vi.fn(),
  getApprovalSettings: vi.fn(),
  setApprovalMode: vi.fn(async () => ({})),
  addAlwaysAllow: vi.fn(async () => ({})),
  activateWorkingDir: vi.fn(),
  onConnection: vi.fn(),
  messageGoesOut: vi.fn(),
  notSent: vi.fn(),
  waitsAgain: vi.fn(),
  expandFileMentions: vi.fn(),
  takeBack: vi.fn(async () => {}),
  setup: null as { phase: string } | null,
  tellSetup: () => {},
}))
vi.mock('@/lib/chat-folder-setup', async (original) => ({
  ...(await original<typeof import('@/lib/chat-folder-setup')>()),
  folderSetup: () => mocks.setup,
  onFolderSetups: (listener: () => void) => {
    mocks.tellSetup = listener
    return () => {}
  },
}))
vi.mock('@/lib/worktree-ahead', () => ({
  messageGoesOut: mocks.messageGoesOut,
  notSent: mocks.notSent,
  waitsAgain: mocks.waitsAgain,
  writing: vi.fn(),
}))
vi.mock('@/lib/file-mentions', async (original) => ({
  ...(await original<typeof import('@/lib/file-mentions')>()),
  expandFileMentions: mocks.expandFileMentions,
}))
vi.mock('@/lib/unused-worktrees', async (original) => ({
  ...(await original<typeof import('@/lib/unused-worktrees')>()),
  takeBack: mocks.takeBack,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    addConnectionStateListener: mocks.onConnection,
  }),
}))
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<typeof import('@/lib/working-dir')>()),
  activateWorkingDir: mocks.activateWorkingDir,
}))
vi.mock('@/lib/backend/approval-gate-config', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-gate-config')>()),
  loadApprovalGateDefaults: async () => ({
    defaultMode: 'full',
    allowlist: ['shell::ls'],
  }),
}))
vi.mock('@/lib/backend/approval-settings', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-settings')>()),
  getApprovalSettings: mocks.getApprovalSettings,
  setApprovalMode: mocks.setApprovalMode,
  addAlwaysAllow: mocks.addAlwaysAllow,
}))
vi.mock('@/lib/chat-start', async (original) => ({
  ...(await original<typeof import('@/lib/chat-start')>()),
  startNewChat: mocks.startNewChat,
  startChatsTogether: mocks.startChatsTogether,
  keepChatStart: mocks.keepChatStart,
}))
vi.mock('@/components/chat/agent-options/use-agent-options', () => ({
  optionChanges: mocks.optionChanges,
}))
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: mocks.uploadAttachments,
}))

import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { emptyConversation } from '@/hooks/use-conversations'
import type { Attachment, Conversation, ModelOption } from '@/types/chat'
import { predictedUserEntryId } from './backend/harness-send'
import type { ChatProject } from './backend/projects'
import {
  backgroundNotices,
  dismissBackgroundNotice,
  noticeBackgroundStart,
} from './background-notices'
import { beginChatStart, isChatStarting, stopChatStart } from './chat-start'
import { composerRefills } from './composer-refills'
import {
  forgetPageForTests,
  goingMessage,
  heldMessages,
  holdMessage,
  holdSent,
  keepReturned,
  releaseMessage,
  takeHeldMessage,
} from './held-message'
import { forgetAllowedHereForTests } from './project-scripts'
import {
  allowScript,
  refuseScript,
  scriptRunsOf,
  seedScriptRunsForTests,
} from './script-runs'
import {
  type BackgroundDeps,
  draftLike,
  noticeInterruptedSends,
  startInBackground,
} from './start-in-background'

const models = [
  { id: 'a::one', label: 'One' },
  { id: 'b::two', label: 'Two' },
] as ModelOption[]
const chat = (over: Partial<Conversation> = {}): Conversation => ({
  ...emptyConversation('a::one', 'high'),
  workingDir: '/w/acme',
  ...over,
})
const file: Attachment = {
  id: 'f1',
  name: 'plan.txt',
  size: 4,
  type: 'text/plain',
  file: new File(['plan'], 'plan.txt', { type: 'text/plain' }),
}
const place = (n: number) => ({
  folder: `/w/acme.chat-${n}`,
  worktree: { path: `/w/acme.chat-${n}`, folder: `/w/acme.chat-${n}` },
  projectId: 'prj_a',
})

let list: Conversation[]
let texts: Map<string, string>
let files: Map<string, Attachment[]>
let send: ReturnType<typeof vi.fn<BackgroundDeps['send']>>
let ensureSession: ReturnType<
  typeof vi.fn<BackgroundDeps['chats']['ensureSession']>
>
const appendMessage = vi.fn()
const settleUnsentMessage = vi.fn()
let deps: BackgroundDeps

beforeEach(() => {
  sessionStorage.clear()
  forgetPageForTests()
  vi.clearAllMocks()
  mocks.optionChanges.mockReturnValue(null)
  mocks.getApprovalSettings.mockResolvedValue({
    mode: 'manual',
    mode_set_at: 0,
  })
  mocks.setApprovalMode.mockResolvedValue({})
  mocks.activateWorkingDir.mockImplementation(async (path: string) => ({
    status: 'valid',
    path,
  }))
  mocks.onConnection.mockImplementation((listener: (s: string) => void) => {
    listener('connected')
    return () => {}
  })
  mocks.startNewChat.mockResolvedValue(place(1))
  mocks.startChatsTogether.mockImplementation(async (_chat, count: number) =>
    Array.from({ length: count }, (_, at) => place(at + 1)),
  )
  mocks.uploadAttachments.mockImplementation(async (session: string) => ({
    blocks: [{ type: 'file', attachment_id: `${session}-f1` }],
    uploaded: [{ id: 'f1', attachmentId: `${session}-f1`, name: 'plan.txt' }],
    failures: [],
  }))
  list = []
  texts = new Map()
  files = new Map()
  send = vi.fn<BackgroundDeps['send']>(async () => {})
  ensureSession = vi.fn<BackgroundDeps['chats']['ensureSession']>(
    async () => {},
  )
  deps = {
    chats: {
      addDraft: (draft) => {
        if (!list.some((c) => c.id === draft.id)) list.push(draft)
      },
      hasConversation: (id) => list.some((c) => c.id === id),
      appendMessage,
      settleUnsentMessage,
      ensureSession,
      getDraftText: (id) => texts.get(id),
      setDraftText: (id, text) => void texts.set(id, text),
      getDraftAttachments: (id) => files.get(id),
      setDraftAttachments: (id, next) => void files.set(id, next),
    },
    send,
    modelOf: ({ model }) => models.find((option) => option.id === model),
    harnessOf: (c) => c.harness ?? 'iii',
    permissionMode: 'manual',
  }
})

const message = { text: 'fix the build', attachments: [file] }

describe('the unsent chat it was', () => {
  it('is told of the send before the composer empties, and when it came back', async () => {
    const told: string[] = []
    deps.chats.beginFirstSend = (id) => void told.push(`begin ${id}`)
    deps.chats.endFirstSend = (id) => void told.push(`end ${id}`)
    const draft = chat()
    send.mockRejectedValue(new Error('disk full'))
    const run = startInBackground(message, [draft], deps)
    expect(told).toEqual([`begin ${draft.id}`])
    expect((await run)[0]).toMatchObject({ state: 'draft' })
    expect(told).toEqual([`begin ${draft.id}`, `end ${draft.id}`])
  })

  it('is let go of by all when several could not get their worktrees', async () => {
    const begun = new Set<string>()
    deps.chats.beginFirstSend = (id) => void begun.add(id)
    deps.chats.endFirstSend = (id) => void begun.delete(id)
    mocks.startChatsTogether.mockRejectedValue(new Error('disk full'))
    const run = startInBackground(message, [chat(), chat()], deps)
    expect(begun.size).toBe(2)
    await expect(run).rejects.toThrow('disk full')
    expect(begun.size).toBe(0)
  })

  it('keeps its message when another tab is sending it right now', async () => {
    const draft = chat()
    localStorage.setItem(`iii-unsent-going:${draft.id}`, String(Date.now()))
    const [start] = await startInBackground(message, [draft], deps)
    localStorage.clear()
    expect(start).toMatchObject({
      state: 'draft',
      reason: expect.stringContaining('another tab'),
    })
    expect(send).not.toHaveBeenCalled()
    expect(texts.get(draft.id)).toBe('fix the build')
    expect(files.get(draft.id)).toEqual([file])
  })

  it('has nothing made ahead any more once its message goes out', async () => {
    const draft = chat()
    await startInBackground(message, [draft], deps)
    expect(mocks.messageGoesOut).toHaveBeenCalledExactlyOnceWith(draft.id)
    expect(mocks.notSent).not.toHaveBeenCalled()
    // With a place of its own, what was made while it was written goes.
    const two = [chat(), chat()]
    await startInBackground(message, two, deps)
    expect(mocks.notSent.mock.calls).toEqual(two.map(({ id }) => [id]))
  })
})

describe('one chat', () => {
  it('starts in its worktree and sends the message once, with its choices', async () => {
    const draft = chat({ harness: 'claude-code', skills: ['review'] })
    const [start] = await startInBackground(message, [draft], deps)

    expect(start).toEqual({ chatId: draft.id, state: 'started', notices: [] })
    expect(ensureSession).toHaveBeenCalledWith(draft.id, 'fix the build', {
      workingDir: '/w/acme.chat-1',
      keepFolder: true,
      projectId: 'prj_a',
    })
    expect(send).toHaveBeenCalledTimes(1)
    const [words, model, options] = send.mock.calls[0]
    expect([words, model]).toEqual(['fix the build', 'a::one'])
    expect(options).toMatchObject({
      sessionId: draft.id,
      harness: 'claude-code',
      thinkingLevel: 'high',
      skills: ['review'],
      workingDir: '/w/acme.chat-1',
      attachedFiles: [{ attachment_id: `${draft.id}-f1` }],
    })
    expect(texts.size).toBe(0)
    expect(isChatStarting(draft.id)).toBe(false)
  })

  describe('with a setup script nobody has allowed yet', () => {
    const setup = {
      id: 'setup',
      name: 'Setup',
      command: 'make',
      on_worktree_create: true,
      wait: true,
    }
    const withScript = (n: number, script: object = setup) => {
      const project = { id: 'prj_a', folders: ['/w/acme'], scripts: [script] }
      const made = place(n)
      const origin = { dir: '/w/acme', project }
      return { ...made, worktree: { ...made.worktree, origin } }
    }
    const asksIn = (id: string) => ({
      chatId: id,
      title: 'fix the build',
      asks: 'Setup',
      holds: true,
    })
    const states = (id: string) => scriptRunsOf(id).map(({ state }) => state)
    beforeEach(() => {
      localStorage.clear()
      forgetAllowedHereForTests()
      mocks.startNewChat.mockResolvedValue(withScript(1))
      mocks.startChatsTogether.mockImplementation(
        async (_chat, count: number) =>
          Array.from({ length: count }, (_, at) => withScript(at + 1)),
      )
    })

    afterEach(() => {
      seedScriptRunsForTests([])
      for (const { chatId } of backgroundNotices())
        dismissBackgroundNotice(chatId)
    })

    it('holds the message, says so, and lets it go after a no', async () => {
      const draft = chat()
      const run = startInBackground(message, [draft], deps)
      await vi.waitFor(() =>
        expect(backgroundNotices()).toEqual([asksIn(draft.id)]),
      )
      expect(send).not.toHaveBeenCalled()
      // Its words are only in this tab.
      const leaving = new Event('beforeunload', { cancelable: true })
      window.dispatchEvent(leaving)
      expect(leaving.defaultPrevented).toBe(true)
      refuseScript(scriptRunsOf(draft.id)[0].jobId)
      expect(backgroundNotices()).toEqual([])
      await run
      expect(send).toHaveBeenCalledTimes(1)
      const later = new Event('beforeunload', { cancelable: true })
      window.dispatchEvent(later)
      expect(later.defaultPrevented).toBe(false)
    })

    it('takes one yes for the same command in every chat', async () => {
      const [one, two] = [chat(), chat()]
      const run = startInBackground(message, [one, two], deps)
      await vi.waitFor(() => expect(states(two.id)).toEqual(['asking']))
      allowScript(scriptRunsOf(one.id)[0].jobId)
      expect(states(one.id)).not.toContain('asking')
      expect(states(two.id)).not.toContain('asking')
      expect(backgroundNotices()).toEqual([])
      // There is no engine here: neither starts, and that keeps no message.
      await run
      expect(send).toHaveBeenCalledTimes(2)
    })

    it('gives the message back on Stop, and an answer later hides nothing', async () => {
      const draft = chat()
      const run = startInBackground(message, [draft], deps)
      await vi.waitFor(() => expect(states(draft.id)).toEqual(['asking']))
      stopChatStart(draft.id)
      const [start] = await run
      expect(start).toMatchObject({
        state: 'draft',
        reason: 'stopped before it was sent',
      })
      noticeBackgroundStart({
        chatId: draft.id,
        title: 'fix the build',
        reason: 'stopped',
      })
      refuseScript(scriptRunsOf(draft.id)[0].jobId)
      expect(backgroundNotices()).toMatchObject([{ reason: 'stopped' }])
      expect(send).not.toHaveBeenCalled()
    })

    it('says that it asks, also when nothing waits for it', async () => {
      mocks.startNewChat.mockResolvedValue(
        withScript(1, { ...setup, wait: undefined }),
      )
      const draft = chat()
      await startInBackground(message, [draft], deps)
      expect(send).toHaveBeenCalledTimes(1)
      noticeBackgroundStart({ chatId: draft.id, title: 'fix the build' })
      expect(backgroundNotices()).toEqual([
        { chatId: draft.id, title: 'fix the build', asks: 'Setup' },
      ])
    })
  })

  it('takes the lines of a file named in the words along, from its folder', async () => {
    mocks.expandFileMentions.mockResolvedValueOnce({
      blocks: ['<lines 3-9>'],
      attachments: [{ path: 'src/a.ts:3-9', size: 7 }],
      failures: [{ path: 'src/b.ts:1-2', reason: 'not found' }],
    })
    const text = 'why #file(src/a.ts:3-9) and #file(src/b.ts:1-2)?'
    const [start] = await startInBackground(
      { text, attachments: [] },
      [chat()],
      deps,
    )
    const [words, , options] = send.mock.calls[0]
    expect(words).toBe(text)
    expect(options).toMatchObject({ attachedBlocks: ['<lines 3-9>'] })
    expect(mocks.expandFileMentions.mock.calls[0][0]).toBe(options?.workingDir)
    expect(start.notices).toEqual(['could not attach src/b.ts:1-2: not found'])
    const row = appendMessage.mock.calls.at(-1)?.[1]
    expect(row?.attachments).toMatchObject([{ name: 'src/a.ts:3-9' }])
  })

  it('says at the top that a worktree could not be made, until it is decided', async () => {
    let made = (_: unknown) => {}
    mocks.startNewChat.mockReturnValue(
      new Promise((resolve) => {
        made = resolve
      }),
    )
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.startNewChat).toHaveBeenCalled())
    const tell = (phase: string) => {
      mocks.setup = { phase }
      mocks.tellSetup()
    }
    tell('running')
    expect(backgroundNotices()).toEqual([])
    tell('failed')
    expect(backgroundNotices()).toMatchObject([
      { chatId: draft.id, waits: true },
    ])
    tell('running')
    expect(backgroundNotices()).toEqual([])
    tell('failed')
    made(place(1))
    await run
    expect(backgroundNotices()).toEqual([])
    mocks.setup = null
  })

  it('takes the worktree back that was made for a chat that starts already', async () => {
    mocks.startChatsTogether.mockResolvedValue([place(1), place(2)])
    const [busy, free] = [chat(), chat()]
    const begun = beginChatStart(busy.id)
    const starts = await startInBackground(message, [busy, free], deps)
    begun?.end()
    expect(starts.map(({ state }) => state)).toEqual(['draft', 'started'])
    expect(mocks.takeBack.mock.calls).toEqual([[place(1).worktree.path]])
  })

  it('shows the message while it starts, and in the chat as the same row', async () => {
    let made = (_: unknown) => {}
    mocks.startNewChat.mockReturnValue(
      new Promise((resolve) => {
        made = resolve
      }),
    )
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    const going = goingMessage(draft.id)
    expect(going).toMatchObject({ content: 'fix the build' })
    expect(going?.attachments).toEqual([file])
    made({ ...place(1), notice: 'its own worktree' })
    await run
    // Where it works stands before the message, as in a chat on screen.
    expect(appendMessage.mock.calls.map(([, row]) => row)).toMatchObject([
      { role: 'system', content: 'its own worktree', tone: 'info' },
      { role: 'user', id: going?.id, createdAt: going?.createdAt },
    ])
    expect(goingMessage(draft.id)).toBeUndefined()
  })

  it('a profile goes alone, without a prompt or skills beside it', async () => {
    const draft = chat({
      agentProfile: { id: 'reviewer', name: 'Reviewer' },
      skills: ['review'],
    })
    await startInBackground(message, [draft], deps)
    const options = send.mock.calls[0][2]
    expect(options).toMatchObject({ agent: 'reviewer' })
    expect(options).not.toHaveProperty('skills')
    expect(options).not.toHaveProperty('systemPrompt')
  })

  it('keeps the message for a reload while its worktree is made', async () => {
    let made = (_: unknown) => {}
    mocks.startNewChat.mockReturnValue(
      new Promise((resolve) => {
        made = resolve
      }),
    )
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.startNewChat).toHaveBeenCalled())
    expect(isChatStarting(draft.id)).toBe(true)
    expect(heldMessages()).toMatchObject([
      { chatId: draft.id, text: 'fix the build' },
    ])
    made(place(1))
    await run
    expect(heldMessages()).toEqual([])
  })

  it.each([
    [
      'no worktree',
      () => mocks.startNewChat.mockRejectedValue(new Error('disk full')),
      'disk full',
    ],
    [
      'no session',
      () => ensureSession.mockRejectedValue(new Error('no harness')),
      'no harness',
    ],
    [
      'an agent option refused',
      () =>
        mocks.optionChanges.mockReturnValue(Promise.reject(new Error('no'))),
      'no',
    ],
    [
      'the message refused',
      () => send.mockRejectedValue(new Error('refused')),
      'refused',
    ],
  ])('%s: the words and files are its draft again', async (_, fail, reason) => {
    fail()
    const draft = chat()
    texts.set(draft.id, 'typed meanwhile')
    const [start] = await startInBackground(message, [draft], deps)
    expect(start).toMatchObject({ state: 'draft', reason })
    // As any message that was not sent: ahead of what was typed since.
    expect(texts.get(draft.id)).toBe('fix the build\n\ntyped meanwhile')
    expect(files.get(draft.id)).toEqual([file])
    expect(isChatStarting(draft.id)).toBe(false)
  })

  it('is taken in by the composer of a view that is open', async () => {
    mocks.startNewChat.mockRejectedValue(new Error('disk full'))
    const draft = chat()
    let shown: unknown[] = []
    const refill = () => {
      shown = [texts.get(draft.id), files.get(draft.id)]
    }
    composerRefills.set(draft.id, new Set([refill]))
    await startInBackground(message, [draft], deps)
    composerRefills.delete(draft.id)
    expect(shown).toEqual(['fix the build', [file]])
  })

  it('stays held until the session has it, in the list or not', async () => {
    const [refused, unmade] = [chat(), chat()]
    send.mockRejectedValue(new Error('refused'))
    await startInBackground(message, [refused], deps)
    expect(heldMessages()).toEqual([])
    expect(heldMessages(true)).toMatchObject([
      { chatId: refused.id, text: 'fix the build', returned: true },
    ])
    ensureSession.mockRejectedValue(new Error('no harness'))
    await startInBackground(message, [unmade], deps)
    expect(heldMessages()).toMatchObject([
      { chatId: unmade.id, returned: true },
    ])
  })

  it('shows its message, which also asks for a title, before it goes out', async () => {
    const draft = chat()
    await startInBackground(message, [draft], deps)
    const key = send.mock.calls[0][2]?.messageId ?? ''
    expect(appendMessage).toHaveBeenCalledWith(
      draft.id,
      expect.objectContaining({
        id: predictedUserEntryId(key),
        role: 'user',
        content: 'fix the build',
      }),
    )
    expect(appendMessage.mock.invocationCallOrder[0]).toBeLessThan(
      send.mock.invocationCallOrder[0],
    )
  })

  it.each([
    ['arrived all the same', true, 'started', undefined],
    ['did not arrive', false, 'draft', 'gone'],
    ['may have arrived', undefined, 'draft', 'gone. Look before'],
  ])('a send without an answer that %s', async (_, arrived, state, reason) => {
    send.mockRejectedValue(new Error('gone'))
    deps.hasMessage = vi.fn(async () => arrived)
    const [start] = await startInBackground(message, [chat()], deps)
    expect(start.state).toBe(state)
    expect(start.reason ?? '').toContain(reason ?? '')
    expect(start.unsure ?? false).toBe(arrived === undefined)
    expect(texts.size).toBe(state === 'draft' ? 1 : 0)
  })

  it('repeats only once the connection is back', async () => {
    let tell = (_: string) => {}
    mocks.onConnection.mockImplementation((listener: (s: string) => void) => {
      tell = listener
      return () => {}
    })
    send.mockRejectedValueOnce(new Error('offline'))
    const run = startInBackground(message, [chat()], deps)
    await vi.waitFor(() => expect(mocks.onConnection).toHaveBeenCalled())
    expect(send).toHaveBeenCalledTimes(1)
    tell('connected')
    expect((await run)[0].state).toBe('started')
    expect(send).toHaveBeenCalledTimes(2)
  })

  it('Stop while it waits for the connection sends nothing again', async () => {
    mocks.onConnection.mockImplementation(() => () => {})
    send.mockRejectedValueOnce(new Error('offline'))
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.onConnection).toHaveBeenCalled())
    // A reload finds the message, and opening the chat takes nothing back.
    expect(heldMessages(true)).toMatchObject([
      { chatId: draft.id, text: 'fix the build', sent: expect.any(String) },
    ])
    expect(await takeHeldMessage(draft.id)).toBeNull()
    expect(stopChatStart(draft.id)).toBe(true)
    expect((await run)[0].state).toBe('draft')
    expect(send).toHaveBeenCalledTimes(1)
    expect(heldMessages(true)).toMatchObject([{ returned: true }])
  })

  it('never runs in another folder when its own is gone', async () => {
    mocks.startNewChat.mockResolvedValue(null)
    mocks.activateWorkingDir.mockResolvedValue({
      status: 'recovered',
      path: '/w/default',
    })
    const [start] = await startInBackground(message, [chat()], deps)
    expect(start.reason).toContain('/w/acme')
    expect(ensureSession).not.toHaveBeenCalled()
  })

  it('sends nothing for a chat that is deleted while it starts', async () => {
    mocks.startNewChat.mockReturnValue(new Promise(() => {}))
    const draft = chat()
    // Only a start that is over lets go of what was made for the chat.
    const starting: boolean[] = []
    mocks.notSent.mockImplementationOnce((id: string) => {
      starting.push(isChatStarting(id))
    })
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.startNewChat).toHaveBeenCalled())
    list = []
    stopChatStart(draft.id)
    expect((await run)[0].state).toBe('deleted')
    expect(mocks.notSent).toHaveBeenCalledWith(draft.id)
    expect(starting).toEqual([false])
    expect(send).not.toHaveBeenCalled()
    expect(texts.size).toBe(0)
    expect(heldMessages()).toEqual([])
  })

  it('sets the mode the person sees before the message goes out', async () => {
    const draft = chat()
    await startInBackground(message, [draft], deps)
    // Not the engine's own default, which is looser here.
    expect(mocks.setApprovalMode).toHaveBeenCalledWith(draft.id, 'manual')
    expect(mocks.addAlwaysAllow).toHaveBeenCalledWith(draft.id, 'shell::ls')
    expect(mocks.setApprovalMode.mock.invocationCallOrder[0]).toBeLessThan(
      send.mock.invocationCallOrder[0],
    )
  })

  it('sets no mode any more once the message is back in the draft', async () => {
    let answer = (_: unknown) => {}
    mocks.getApprovalSettings.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    deps.permissionMode = 'full'
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.getApprovalSettings).toHaveBeenCalled())
    stopChatStart(draft.id)
    expect((await run)[0].state).toBe('draft')
    // The gate is there again, and the person may have picked another one.
    answer({ mode: 'manual', mode_set_at: 1 })
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(mocks.setApprovalMode).not.toHaveBeenCalled()
    expect(send).not.toHaveBeenCalled()
  })

  it("takes the engine's default while the mode is still being read", async () => {
    deps.permissionMode = 'stored'
    const draft = chat()
    await startInBackground(message, [draft], deps)
    expect(mocks.setApprovalMode).toHaveBeenCalledWith(draft.id, 'full')
  })

  it('leaves a mode that is set already, with what was allowed since', async () => {
    mocks.getApprovalSettings.mockResolvedValue({
      mode: 'manual',
      mode_set_at: 5,
    })
    await startInBackground(message, [chat()], deps)
    expect(mocks.setApprovalMode).not.toHaveBeenCalled()
    expect(mocks.addAlwaysAllow).not.toHaveBeenCalled()
  })

  it('sends nothing when the mode cannot be set', async () => {
    // The gate answers with its default, which is looser than what was seen.
    mocks.getApprovalSettings.mockResolvedValue({
      mode: 'full',
      mode_set_at: 0,
    })
    mocks.setApprovalMode.mockRejectedValue(new Error('gate is gone'))
    const [start] = await startInBackground(message, [chat()], deps)
    expect(start).toMatchObject({ state: 'draft', reason: 'gate is gone' })
    expect(send).not.toHaveBeenCalled()
  })

  it('never takes another model when the picked one is gone', async () => {
    const draft = chat({ model: 'gone::model' })
    const [start] = await startInBackground(message, [draft], deps)
    expect(start.state).toBe('draft')
    expect(start.reason).toContain("isn't available any more")
    expect(mocks.startNewChat).not.toHaveBeenCalled()
    expect(send).not.toHaveBeenCalled()
  })

  it('repeats a lost answer under the same key', async () => {
    send.mockRejectedValueOnce(new Error('timed out'))
    const [start] = await startInBackground(message, [chat()], deps)
    expect(start.state).toBe('started')
    const keys = send.mock.calls.map(([, , options]) => options?.messageId)
    expect(keys).toHaveLength(2)
    expect(keys[0]).toBe(keys[1])
  })

  it('Stop while it starts gives the message back and sends nothing', async () => {
    mocks.startNewChat.mockReturnValue(new Promise(() => {}))
    const draft = chat()
    const run = startInBackground(message, [draft], deps)
    await vi.waitFor(() => expect(mocks.startNewChat).toHaveBeenCalled())
    stopChatStart(draft.id)
    expect((await run)[0].state).toBe('draft')
    expect(texts.get(draft.id)).toBe('fix the build')
    expect(send).not.toHaveBeenCalled()
  })

  it('leaves Stop to the harness once the message is on its way', async () => {
    let starting: boolean | undefined
    const draft = chat()
    send.mockImplementation(async () => {
      starting = isChatStarting(draft.id)
    })
    await startInBackground(message, [draft], deps)
    expect(starting).toBe(false)
  })
})

describe('several chats', () => {
  it('each has its own worktree, model and copy of the files', async () => {
    const first = chat()
    const second = draftLike(first, { model: 'b::two', harness: 'codex' })
    const starts = await startInBackground(message, [first, second], deps)
    expect(starts.map((s) => s.state)).toEqual(['started', 'started'])
    expect(mocks.startNewChat).not.toHaveBeenCalled()
    const sent = new Map(
      send.mock.calls.map(([, model, options]) => [model, options]),
    )
    expect(sent.get('a::one')).toMatchObject({
      workingDir: '/w/acme.chat-1',
      attachedFiles: [{ attachment_id: `${first.id}-f1` }],
    })
    expect(sent.get('b::two')).toMatchObject({
      workingDir: '/w/acme.chat-2',
      harness: 'codex',
      attachedFiles: [{ attachment_id: `${second.id}-f1` }],
    })
  })

  it('none starts and none is left in the list without all worktrees', async () => {
    mocks.startChatsTogether.mockRejectedValue(new Error('disk full'))
    await expect(
      startInBackground(message, [chat(), chat()], deps),
    ).rejects.toThrow('disk full')
    expect(list).toEqual([])
    expect(texts.size).toBe(0)
  })

  it('a chat without a session keeps its worktree for the next try', async () => {
    ensureSession.mockImplementation(async (id) => {
      if (id === chats[1].id) throw new Error('no harness')
    })
    const chats = [chat(), chat({ model: 'b::two' })]
    const starts = await startInBackground(message, chats, deps)
    expect(starts.map((s) => s.state)).toEqual(['started', 'draft'])
    // With the folder the person had, not the worktree's.
    expect(mocks.keepChatStart.mock.calls).toEqual([
      [
        expect.objectContaining({ id: chats[1].id, workingDir: '/w/acme' }),
        place(2),
      ],
    ])
  })

  it('one refused message is a draft; the other chat goes on', async () => {
    send.mockImplementation(async (_words, model) => {
      if (model === 'b::two') throw new Error('refused')
    })
    const chats = [chat(), chat({ model: 'b::two' })]
    const starts = await startInBackground(message, chats, deps)
    expect(starts.map((s) => s.state)).toEqual(['started', 'draft'])
    expect([...texts.keys()]).toEqual([chats[1].id])
    expect(list.find((c) => c.id === chats[1].id)?.model).toBe('b::two')
  })
})

describe('the next new chat', () => {
  it('takes over the choices, not what was written', () => {
    const from = chat({
      title: 'Build',
      titleManual: true,
      draftText: 'words',
      projectId: 'prj_a',
      harness: 'codex',
      memoryBank: 'work',
    })
    const next = draftLike(from)
    expect(next).toMatchObject({
      model: 'a::one',
      thinkingLevel: 'high',
      workingDir: '/w/acme',
      projectId: 'prj_a',
      harness: 'codex',
      memoryBank: 'work',
      draft: true,
    })
    expect(next.id).not.toBe(from.id)
    expect(next.draftText).toBeUndefined()
    expect(next.titleManual).toBeFalsy()
  })

  it("goes to the project's own folder, not into the chat's worktree", () => {
    const from = chat({
      workingDir: '/w/acme.chat-1',
      projectId: 'p',
      keepFolder: true,
    })
    // The list of projects isn't read, or the project is gone.
    expect(draftLike(from)).toMatchObject({ workingDir: null })
    seedChatProjectsForTests([
      { id: 'p', name: 'Acme', folders: ['/w/acme'] } as ChatProject,
    ])
    expect(draftLike(from)).toMatchObject({
      workingDir: '/w/acme',
      projectId: 'p',
    })
    expect(draftLike(from).keepFolder).toBeUndefined()
    seedChatProjectsForTests(null)
  })
})

describe('a message that a reload left on its way', () => {
  const left = (id: string) => {
    holdMessage(chat({ id }), 'fix the build', [])
    holdSent(id, 'e_1')
    forgetPageForTests()
  }

  it('is not taken back when it has arrived', async () => {
    left('a')
    expect(await takeHeldMessage('a', async () => true)).toBeNull()
    expect(heldMessages(true)).toEqual([])
    left('b')
    await noticeInterruptedSends(async () => true)
    expect(backgroundNotices()).toEqual([])
    expect(heldMessages(true)).toEqual([])
  })

  it('is nothing to speak of while this page sends it', async () => {
    holdMessage(chat({ id: 'a' }), 'fix the build', [])
    holdSent('a', 'e_1')
    await noticeInterruptedSends(async () => false)
    expect(backgroundNotices()).toEqual([])
    releaseMessage('a')
  })

  it('is another one once the person has written on', async () => {
    left('a')
    await takeHeldMessage('a', async () => undefined)
    keepReturned('a', { text: 'fix the build, and the docs' })
    forgetPageForTests()
    // The first one did arrive; these words did not.
    expect(await takeHeldMessage('a', async () => true)).toMatchObject({
      text: 'fix the build, and the docs',
      unsure: false,
    })
    releaseMessage('a')
  })

  it('says so when it has not, and when nobody knows', async () => {
    left('a')
    await noticeInterruptedSends(async () => false)
    expect(backgroundNotices().map((n) => n.chatId)).toEqual(['a'])
    dismissBackgroundNotice('a')
    expect(await takeHeldMessage('a', async () => false)).toMatchObject({
      text: 'fix the build',
      unsure: false,
    })
    releaseMessage('a')
    left('b')
    await noticeInterruptedSends(async () => undefined)
    expect(backgroundNotices()).toMatchObject([{ chatId: 'b', unsure: true }])
    dismissBackgroundNotice('b')
    expect(await takeHeldMessage('b', async () => undefined)).toMatchObject({
      unsure: true,
    })
  })
})
