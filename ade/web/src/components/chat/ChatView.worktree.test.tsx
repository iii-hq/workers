// @vitest-environment jsdom
import { act, type ComponentProps, type ReactElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { type ChatStart, isChatStarting, stopChatStart } from '@/lib/chat-start'
import type { FolderSetup } from '@/lib/folder-setup'
import {
  heldMessages,
  holdMessage,
  isMessageHeld,
  releaseMessage,
} from '@/lib/held-message'
import type { Conversation, Message } from '@/types/chat'
import type { ComposerSubmitPayload } from './composer/host'
import type { FolderSetupCard } from './FolderSetupCard'

const mocks = vi.hoisted(() => ({
  validate: vi.fn<(dir: string) => Promise<unknown>>(),
  /** The agent's option that is still on its way. */
  changes: null as Promise<void> | null,
  /** Whether the message's row found its spot as it was first drawn. */
  formed: undefined as boolean | undefined,
  list: null as null | {
    messages: Message[]
    isThinking?: boolean
    thinkingDetail?: string
    setupCard?: ReactElement<ComponentProps<typeof FolderSetupCard>>
  },
  models: [{ id: 'openai::one', label: 'one' }],
  keys: ['openai::one'],
  none: [] as never[],
  order: [] as string[],
  start: vi.fn<(chat: unknown) => Promise<ChatStart | null>>(),
  session: vi.fn(),
  typed: undefined as string | undefined,
  setup: null as FolderSetup | null,
  resumes: false,
  choose: vi.fn(),
  setDraftText: vi.fn(),
  setDraftAttachments: vi.fn(),
  append: vi.fn(),
  updateDir: vi.fn(),
  gone: false,
  stream: vi.fn<ChatBackend['stream']>(async function* (_text, _model, to) {
    to?.onSent?.()
    yield* []
  }),
  newChatHere: undefined as undefined | (() => void),
  open: vi.fn(),
  composer: null as null | {
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
    onStop: () => void
    isStreaming?: boolean
    submitBlocked?: boolean
    workingDirPending?: boolean
    onWorkingDirChange?: (dir: string) => void
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => Promise.reject(new Error('no engine in tests')),
  }),
}))
vi.mock('@/lib/chat-start', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  startNewChat: mocks.start,
}))
vi.mock('@/lib/chat-folder-setup', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  folderSetup: () => mocks.setup,
  chooseSetup: mocks.choose,
  resumesSetup: async () => {
    const { resumes } = mocks
    mocks.resumes = false
    return resumes
  },
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  validateWorkspaceDir: mocks.validate,
  activateWorkingDir: async (path: string) =>
    mocks.gone
      ? { status: 'recovered', path: '/w/default' }
      : { status: 'valid', path },
  fetchDefaultWorkingDir: async () => null,
  fetchNewChatWorkingDir: async () => null,
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    ensureSession: async (...args: unknown[]) => {
      mocks.order.push('session')
      mocks.session(...args)
    },
    getDraftText: () => mocks.typed,
    getDraftAttachments: () => undefined,
    setDraftText: mocks.setDraftText,
    setDraftAttachments: mocks.setDraftAttachments,
    saveDetails: vi.fn(),
    setHarness: vi.fn(),
    shellAvailable: true,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('@/hooks/use-model-picker-source', () => ({
  useModelPickerSource: () => ({
    modelOptions: mocks.models,
    catalogKeys: mocks.keys,
    catalogLoading: false,
    presentProviders: mocks.none,
    listHarness: null,
    refresh: async () => {},
  }),
}))
vi.mock('./agent-options/use-agent-options', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  optionChanges: () => mocks.changes,
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof mocks.composer>) => {
    mocks.composer = props
    return <textarea />
  },
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: (props: { onNewChatHere?: () => void }) => {
    mocks.newChatHere = props.onNewChatHere
    return null
  },
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: (props: NonNullable<typeof mocks.list>) => {
    mocks.list = props
    const row = props.messages.at(-1)
    if (row?.role === 'user') mocks.formed ??= hasComposerHandoff(row.id)
    return null
  },
}))

import { ChatView } from './ChatView'
import {
  hasComposerHandoff,
  resetComposerHandoff,
  stageComposerHandoff,
} from './composer-handoff'

const backend = {
  id: 'real',
  stream: mocks.stream,
  contextUsage: async () => null,
} as unknown as ChatBackend
const draft: Conversation = {
  id: 'c-new',
  title: 'New chat',
  model: 'openai::one',
  status: 'idle',
  draft: true,
  hydrated: true,
  workingDir: '/w/acme',
  messages: [],
  createdAt: 1,
  updatedAt: 1,
} as Conversation

let root: Root
let host: HTMLDivElement
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  setChatCapabilitiesForTests({ chatSettings: true, projects: true })
  localStorage.clear()
  vi.clearAllMocks()
  mocks.order = []
  mocks.gone = false
  mocks.changes = null
  mocks.formed = undefined
  mocks.typed = undefined
  mocks.setup = null
  mocks.resumes = false
  mocks.validate.mockResolvedValue({ ok: true, path: '/w/acme' })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  sessionStorage.clear()
  await show(draft)
})

/** A mount of its own each time: what leaving the chat and coming back does. */
let mounts = 0
async function show(conversation: Conversation) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          key={++mounts}
          conversation={conversation}
          backend={backend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={mocks.updateDir}
          onOpenNewChat={mocks.open}
          onAppendMessage={mocks.append}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
}
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})
const file = {
  attachmentId: 'stored-f',
  id: 'f',
  name: 'a.txt',
  size: 1,
  type: 'text/plain',
}
const send = () =>
  act(async () => mocks.composer?.onSubmit({ text: 'Go', attachments: [] }))
const inWorktree: ChatStart = {
  folder: '/w/acme.chat-1',
  worktree: {
    path: '/w/acme.chat-1',
    folder: '/w/acme.chat-1',
    branch: 'chat-1',
  },
  projectId: 'prj_a',
  notice: 'Fetching from origin failed.',
}
/** Send, and stay in the wait for the worktree until `ready`. */
async function sendAndWait() {
  let ready = (_: ChatStart) => {}
  mocks.start.mockImplementation(() => {
    mocks.order.push('worktree')
    return new Promise((resolve) => {
      ready = resolve
    })
  })
  let sent: Promise<void> | undefined
  await act(async () => {
    sent = mocks.composer?.onSubmit({ text: 'Go', attachments: [file] })
  })
  return {
    finish: async (start = inWorktree) => {
      await act(async () => ready(start))
      await act(async () => sent)
    },
    sent: () => act(async () => sent),
  }
}

it("sends a new chat's first message in its worktree, made before the session", async () => {
  const wait = await sendAndWait()
  expect(mocks.order).toEqual(['worktree'])
  // A reload now finds the message again, whatever is typed meanwhile.
  expect(heldMessages()).toEqual([
    {
      chatId: 'c-new',
      text: 'Go',
      choices: expect.objectContaining({ workingDir: '/w/acme' }),
    },
  ])
  await wait.finish()
  expect(mocks.order).toEqual(['worktree', 'session'])
  expect(mocks.session).toHaveBeenCalledWith('c-new', 'Go', {
    workingDir: '/w/acme.chat-1',
    projectId: 'prj_a',
    keepFolder: true,
  })
  expect(mocks.stream).toHaveBeenCalledWith(
    'Go',
    'openai::one',
    expect.objectContaining({ workingDir: '/w/acme.chat-1' }),
  )
  expect(mocks.append).toHaveBeenCalledWith(
    'c-new',
    expect.objectContaining({ content: 'Fetching from origin failed.' }),
  )
  // Sent: it must not come back after the next reload.
  expect(isMessageHeld('c-new')).toBe(false)
  expect(isChatStarting('c-new')).toBe(false)
})

it('is blocked in every view of the chat while it starts, and goes out once', async () => {
  const wait = await sendAndWait()
  await show(draft)
  expect(mocks.composer).toMatchObject({
    submitBlocked: true,
    isStreaming: true,
    workingDirPending: true,
  })
  await send()
  // Its worktree is made of the folder it had: that one stays.
  await act(async () => mocks.composer?.onWorkingDirChange?.('/w/other'))
  expect(mocks.updateDir).not.toHaveBeenCalled()
  await wait.finish()
  expect(mocks.start).toHaveBeenCalledOnce()
  expect(mocks.session).toHaveBeenCalledOnce()
  expect(mocks.stream).toHaveBeenCalledOnce()
  expect(mocks.composer?.submitBlocked).toBe(false)
})

it('sends nothing while another tab sends the first message of the chat', async () => {
  localStorage.setItem('iii-unsent-going:c-new', String(Date.now()))
  await send()
  expect(mocks.start).not.toHaveBeenCalled()
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'Go')
  expect(mocks.append).toHaveBeenCalledWith(
    'c-new',
    expect.objectContaining({
      content: expect.stringContaining('another tab is sending'),
    }),
  )
})

it('gives the message and its files back when it is stopped, from any view', async () => {
  const wait = await sendAndWait()
  await show(draft)
  await act(async () => mocks.composer?.onStop())
  await wait.sent()
  expect(mocks.order).toEqual(['worktree'])
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'Go')
  expect(mocks.setDraftAttachments).toHaveBeenCalledWith('c-new', [file])
  // Kept for a reload, and in the list, until it is sent.
  expect(heldMessages()).toMatchObject([{ text: 'Go', returned: true }])
  // Free again: the next send asks for the worktree, which is still made.
  expect(mocks.composer?.submitBlocked).toBe(false)
  mocks.start.mockResolvedValue(inWorktree)
  await send()
  expect(mocks.stream).toHaveBeenCalledOnce()
})

it('shows the steps in place of the waiting line, with its three ways out', async () => {
  mocks.setup = {
    id: 's',
    revision: 1,
    phase: 'failed',
    startedAt: 1,
    steps: [],
  }
  const wait = await sendAndWait()
  await show(draft)
  expect(mocks.list?.isThinking).toBe(false)
  const card = mocks.list?.setupCard?.props
  expect(card?.setup).toBe(mocks.setup)
  card?.onTryAgain?.()
  card?.onWorkLocally?.()
  expect(mocks.choose.mock.calls).toEqual([
    ['c-new', 'again'],
    ['c-new', 'local'],
  ])
  await act(async () => card?.onCancel?.())
  await wait.sent()
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'Go')
})

it('goes on by itself after a reload in the middle, and only once', async () => {
  // What the page before this one was sending, and words typed since.
  holdMessage(draft, 'Go', [])
  mocks.resumes = true
  mocks.typed = 'Go\n\nand hur'
  mocks.start.mockResolvedValue(inWorktree)
  await show(draft)
  await vi.waitFor(() => expect(mocks.stream).toHaveBeenCalledOnce())
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'and hur')
  expect(mocks.session).toHaveBeenCalledWith(
    'c-new',
    'Go',
    expect.objectContaining({ workingDir: '/w/acme.chat-1' }),
  )
  await show(draft)
  await act(async () => new Promise((resolve) => setTimeout(resolve, 20)))
  expect(mocks.stream).toHaveBeenCalledOnce()
})

it('leaves a message alone that was changed after the reload', async () => {
  holdMessage(draft, 'Go', [])
  mocks.resumes = true
  mocks.typed = 'Go on'
  await show(draft)
  await vi.waitFor(() => expect(mocks.resumes).toBe(false))
  await act(async () => new Promise((resolve) => setTimeout(resolve, 20)))
  expect(mocks.start).not.toHaveBeenCalled()
  expect(mocks.setDraftText).not.toHaveBeenCalled()
})

it('sends nothing when the worktree cannot be made, and gives the text back', async () => {
  mocks.start.mockRejectedValue(new Error('disk full'))
  await send()
  expect(mocks.order).toEqual([])
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'Go')
  expect(mocks.append).toHaveBeenCalledWith(
    'c-new',
    expect.objectContaining({ content: expect.stringContaining('disk full') }),
  )
  expect(isChatStarting('c-new')).toBe(false)
})

it('sends in the picked folder when the chat gets no worktree', async () => {
  mocks.start.mockResolvedValue({ folder: '/w/acme', worktree: null })
  await send()
  expect(mocks.stream).toHaveBeenCalledWith(
    'Go',
    'openai::one',
    expect.objectContaining({ workingDir: '/w/acme' }),
  )
})

it("tells the start what the chat's folder is for", async () => {
  mocks.start.mockResolvedValue(null)
  await show({ ...draft, keepFolder: true, projectId: 'prj_a' })
  await send()
  expect(mocks.start).toHaveBeenCalledWith(
    expect.objectContaining({
      keepFolder: true,
      projectId: 'prj_a',
      workingDir: '/w/acme',
    }),
  )
})

it('opens another chat in this folder as it is, in the same project', async () => {
  await show({ ...draft, draft: undefined, started: true, projectId: 'prj_a' })
  await act(async () => mocks.newChatHere?.())
  expect(mocks.open).toHaveBeenCalledWith(
    expect.objectContaining({
      workingDir: '/w/acme',
      keepFolder: true,
      projectId: 'prj_a',
      text: '',
    }),
  )
})

it('stays where it was when its worktree is gone, and says so at the next message', async () => {
  mocks.gone = true
  const chat = { ...draft, draft: undefined, started: true }
  await show({ ...chat, keepFolder: true })
  await send()
  expect(mocks.updateDir).not.toHaveBeenCalled()
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.append).toHaveBeenCalledWith(
    'c-new',
    expect.objectContaining({
      content: expect.stringContaining("isn't there any more (/w/acme)"),
    }),
  )
  // Nor does any other chat go on in the default folder.
  await show(chat)
  expect(mocks.updateDir).not.toHaveBeenCalled()
})

const rows = () =>
  mocks.list?.messages.filter((message) => message.role === 'user') ?? []

it('shows the message from the first moment, in every view, until its own row is there', async () => {
  const wait = await sendAndWait()
  expect(rows()).toMatchObject([{ content: 'Go', attachments: [file] }])
  expect(mocks.list?.isThinking).toBe(true)
  expect(host.querySelector('[data-welcome]')).toBeNull()
  const [shown] = rows()
  await show(draft)
  expect(rows()).toEqual([shown])
  await wait.finish()
  // The one that is sent has the same id, so it takes its place.
  const sent = mocks.append.mock.calls
    .map(([, message]) => message)
    .find((message) => message.role === 'user')
  expect(sent).toMatchObject({ id: shown.id, createdAt: shown.createdAt })
  await show({ ...draft, draft: undefined, messages: [sent] })
  expect(rows()).toEqual([sent])
})

it('takes the shown message away as its text comes back', async () => {
  const wait = await sendAndWait()
  await act(async () => mocks.composer?.onStop())
  await wait.sent()
  expect(rows()).toEqual([])
  mocks.start.mockRejectedValue(new Error('disk full'))
  await send()
  expect(rows()).toEqual([])
})

/** Send, and stay in the look at the picked folder until `answer`. */
async function sendAndCheck() {
  let answer = (_: unknown) => {}
  mocks.validate.mockImplementation(
    () =>
      new Promise((resolve) => {
        answer = resolve
      }),
  )
  let first: Promise<void> | undefined
  await act(async () => {
    first = mocks.composer?.onSubmit({ text: 'Go', attachments: [] })
  })
  return async (check: unknown) => {
    await act(async () => answer(check))
    await act(async () => first)
  }
}

it('is on its way while the folder is looked at: a second send waits', async () => {
  mocks.start.mockResolvedValue(inWorktree)
  // Two in one tick, before anything is drawn again.
  let answer = (_: unknown) => {}
  mocks.validate.mockImplementation(
    () =>
      new Promise((resolve) => {
        answer = resolve
      }),
  )
  let both: Promise<unknown> | undefined
  await act(async () => {
    const { onSubmit } = mocks.composer ?? {}
    both = Promise.all([
      onSubmit?.({ text: 'Go', attachments: [] }),
      onSubmit?.({ text: 'And this', attachments: [] }),
    ])
  })
  expect(isChatStarting('c-new')).toBe(true)
  expect(heldMessages()).toMatchObject([{ text: 'Go' }])
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'And this')
  await act(async () => answer({ ok: true, path: '/w/acme' }))
  await act(async () => both)
  expect(mocks.start).toHaveBeenCalledOnce()
  expect(mocks.stream).toHaveBeenCalledOnce()
  expect(mocks.stream.mock.calls[0][0]).toBe('Go')
})

it('gives the message back when the picked folder is gone, and holds nothing on its way', async () => {
  const check = await sendAndCheck()
  await check({ ok: false, code: 'S211', error: 'no such folder' })
  expect(mocks.start).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('c-new', 'Go')
  expect(isChatStarting('c-new')).toBe(false)
  expect(rows()).toEqual([])
})

it('does not come back when the chat is deleted while its folder is looked at', async () => {
  const check = await sendAndCheck()
  // What deleting a chat does.
  await act(async () => {
    stopChatStart('c-new')
    releaseMessage('c-new')
  })
  await check({ ok: true, path: '/w/acme' })
  expect(mocks.start).not.toHaveBeenCalled()
  expect(isMessageHeld('c-new')).toBe(false)
})

it("is on its way while the agent's option is: kept for a reload, and gone with the chat", async () => {
  let taken = () => {}
  mocks.changes = new Promise((resolve) => {
    taken = resolve
  })
  let sent: Promise<void> | undefined
  await act(async () => {
    sent = mocks.composer?.onSubmit({ text: 'Go', attachments: [] })
  })
  expect(heldMessages()).toMatchObject([{ text: 'Go' }])
  expect(rows()).toMatchObject([{ content: 'Go' }])
  // What deleting a chat does.
  await act(async () => {
    stopChatStart('c-new')
    releaseMessage('c-new')
    taken()
    await sent
  })
  expect(mocks.start).not.toHaveBeenCalled()
  expect(isMessageHeld('c-new')).toBe(false)
  expect(rows()).toEqual([])
})

it('lets the message form out of the composer, as its row is first drawn', async () => {
  stageComposerHandoff({ left: 1, top: 2, width: 3, height: 4 })
  const wait = await sendAndWait()
  expect(mocks.formed).toBe(true)
  await wait.finish()
  resetComposerHandoff()
})
