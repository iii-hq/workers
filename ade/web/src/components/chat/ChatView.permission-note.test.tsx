// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { resetChatSettingsForTests } from '@/hooks/use-chat-settings'
import type { ChatBackend } from '@/lib/backend'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { PermissionNote } from '@/lib/chat-permissions'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'

const engine = vi.hoisted(() => ({
  mode: 'auto' as string | null,
  skip: false,
  limited: false,
  asked: [] as unknown[],
  parent: null as null | { metadata: Record<string, unknown> },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string, payload: unknown) => {
      if (id === 'claude-code::permissions::list') {
        engine.asked.push(payload)
        if (engine.mode === null) throw new Error('unknown conversation')
        return { groups: [], mode: engine.mode, directories: [] }
      }
      if (id === 'session::get') return engine.parent && { meta: engine.parent }
      if (id === 'harness::limits::get')
        return { limited: engine.limited, always: [] }
      if (id === 'harness::chat-settings::get')
        return { claude_code: { skip_permissions: engine.skip } }
      return {}
    },
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))
const ctx = vi.hoisted(() => ({
  value: { approvalGateAvailable: true, approvalGateMissing: false },
  conversations: [] as unknown[],
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: ctx.conversations,
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    presentProviders: [],
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    ensureSession: async () => {},
    ...ctx.value,
  }),
}))
const composer = vi.hoisted(() => ({
  props: null as null | {
    showPermissionMode?: boolean
    permissionNote?: PermissionNote | null
  },
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof composer.props>) => {
    composer.props = props
    return <textarea />
  },
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))
vi.mock('./ChatAside', () => ({
  CONTEXT_PANE_SHORTCUT: 'Mod+Alt+0',
  ChatAside: () => null,
  QuoteChip: () => null,
  SelectionToolbar: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 's_1',
  title: 'Plan it',
  model: 'claude-code/opus',
  harness: 'claude-code',
  started: true,
  hydrated: true,
  messages: [{ id: 'm1', role: 'user', content: 'Hi', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root | null = null
let answered = () => {}
const backend = {
  id: 'real',
  stream: async function* () {},
  onAskChanged: (_id: string, onEvent: () => void) => {
    answered = onEvent
    return () => {}
  },
}
async function open(conversation: Conversation) {
  const noop = vi.fn()
  root ??= createRoot(document.createElement('div'))
  await act(async () => {
    root?.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend as unknown as ChatBackend}
          modelOptions={[{ id: 'claude-code/opus', label: 'Opus' }]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
  await act(async () => {
    await new Promise((done) => setTimeout(done, 0))
  })
  if (!composer.props) throw new Error('the composer did not mount')
  return composer.props.permissionNote?.label ?? null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Object.assign(engine, {
    mode: 'auto',
    skip: false,
    limited: false,
    asked: [],
    parent: null,
  })
  ctx.value = { approvalGateAvailable: true, approvalGateMissing: false }
  ctx.conversations = []
  composer.props = null
  setChatCapabilitiesForTests({ harnesses: true, projects: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        ...BUILT_IN_HARNESS,
        id: 'claude-code',
        name: 'Claude Code',
        capabilities: { ...ALL_HARNESS_CAPABILITIES, profiles: false },
      },
    ],
  })
  seedChatProjectsForTests([
    { id: 'p_skip', skip_permissions: { mode: 'on' }, folders: [] },
    { id: 'p_plain', folders: [] },
  ] as unknown as ChatProject[])
})
afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  setChatCapabilitiesForTests(null)
  resetChatSettingsForTests()
  setHarnessCatalogForTests(null)
  seedChatProjectsForTests(null)
  vi.unstubAllGlobals()
})

// Prevents: "Manual" over a chat whose agent runs everything without asking.
it("shows Claude Code's own mode in place of iii's", async () => {
  expect(await open(chat)).toBe('Claude Code auto')
  expect(engine.asked).toEqual([{ session_id: 's_1' }])
})

it('says that prompts are skipped once Claude Code runs so', async () => {
  engine.mode = 'bypassPermissions'
  expect(await open(chat)).toBe('Skips prompts')
})

it("says it in a new chat, from its project's setting", async () => {
  const draft = { ...chat, draft: true, started: false, messages: [] }
  expect(await open({ ...draft, projectId: 'p_skip' })).toBe('Skips prompts')
  expect(engine.asked).toEqual([])
})

it('leaves a sub-agent to what its worker reports', async () => {
  engine.mode = 'default'
  const child = { ...chat, projectId: 'p_skip', parentId: 's_0' }
  expect(await open(child)).toBe('Claude Code asks')
})

it('makes no claim about a chat its worker does not know', async () => {
  engine.mode = null
  expect(await open(chat)).toBe('Claude Code decides')
})

it("keeps iii's mode in a chat on iii, and says when nothing asks", async () => {
  const own = { ...chat, harness: 'iii' }
  expect(await open(own)).toBeNull()
  expect(composer.props?.showPermissionMode).toBe(true)
  ctx.value = { approvalGateAvailable: false, approvalGateMissing: true }
  expect(await open(own)).toBe('No prompts')
  // Not known yet: nothing is claimed.
  ctx.value = { approvalGateAvailable: false, approvalGateMissing: false }
  expect(await open(own)).toBeNull()
})

it('leads to the project that decides, not to a switch without effect', async () => {
  await open({ ...chat, projectId: 'p_skip' })
  expect(composer.props?.permissionNote?.opens).toEqual({ project: 'p_skip' })
  await open({ ...chat, projectId: 'p_plain' })
  expect(composer.props?.permissionNote?.opens).toHaveProperty('settings')
})

// Prevents: "Skips prompts" where a card comes for each command.
it('says that a chat held to asking asks, whatever the setting', async () => {
  Object.assign(engine, { mode: 'default', limited: true })
  expect(await open({ ...chat, projectId: 'p_skip' })).toBe('Claude Code asks')
})

it("doesn't go by the general setting while a project can't be read", async () => {
  setChatCapabilitiesForTests({
    harnesses: true,
    projects: true,
    chatSettings: true,
  })
  Object.assign(engine, { mode: null, skip: true })
  // The general setting is known: a chat without a project goes by it.
  expect(await open(chat)).toBe('Skips prompts')
  seedChatProjectsForTests([], 1, 'unavailable')
  expect(await open({ ...chat, projectId: 'p_later' })).toBe(
    'Claude Code decides',
  )
  // Read, and gone: the general setting decides, as in the harness.
  seedChatProjectsForTests([], 2)
  expect(await open({ ...chat, projectId: 'p_later' })).toBe('Skips prompts')
})

it('says that a side chat goes by its chat, with no approval worker', async () => {
  ctx.value = { approvalGateAvailable: false, approvalGateMissing: true }
  const side = {
    ...chat,
    id: 's_side',
    harness: 'iii',
    sessionMetadata: { side_chat_of: 's_main' },
  }
  expect(await open(side)).toBe('No prompts')
  const consults = { harness: 'claude-code', name: 'Claude Code' }
  const sessionMetadata = {
    ...side.sessionMetadata,
    side_chat_consults: consults,
  }
  expect(await open({ ...side, sessionMetadata })).toBe('Same as its chat')
})

it("follows its conversation's project of today in a side chat", async () => {
  const side = {
    ...chat,
    id: 's_side',
    projectId: 'p_plain',
    sessionMetadata: { side_chat_of: 's_main' },
  }
  ctx.conversations = [{ ...chat, id: 's_main', projectId: 'p_skip' }]
  expect(await open(side)).toBe('Skips prompts')
})

// Prevents: "Skips prompts" from a project the conversation has left.
it("doesn't go by its copied project while its conversation isn't found", async () => {
  engine.mode = 'default'
  const side = {
    ...chat,
    id: 's_side',
    projectId: 'p_skip',
    sessionMetadata: { side_chat_of: 's_main' },
  }
  expect(await open(side)).toBe('Claude Code asks')
  expect(composer.props?.permissionNote?.opens).toHaveProperty('settings')
  // Not in the list, but read by its id.
  engine.parent = { metadata: { project_id: 'p_skip' } }
  expect(await open({ ...side, status: 'idle' })).toBe('Skips prompts')
})

it('says at once what an answered card or a new message changed', async () => {
  const settled = () =>
    act(async () => {
      await new Promise((done) => setTimeout(done, 350))
    })
  engine.mode = 'default'
  expect(await open(chat)).toBe('Claude Code asks')
  await settled()
  engine.mode = 'acceptEdits'
  await act(async () => answered())
  await settled()
  expect(composer.props?.permissionNote?.label).toBe('Accepts edits')
  engine.mode = 'plan'
  const next = { id: 'm2', role: 'assistant', content: 'Ok', createdAt: 2 }
  await open({ ...chat, messages: [...chat.messages, next] } as Conversation)
  await settled()
  expect(composer.props?.permissionNote?.label).toBe('Plans first')
})
