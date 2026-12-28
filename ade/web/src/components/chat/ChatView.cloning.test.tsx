// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { Conversation, ModelOption } from '@/types/chat'
import type { Composer as RealComposer } from './Composer'

type ComposerProps = ComponentProps<typeof RealComposer>
const mocks = vi.hoisted(() => ({
  composer: null as unknown,
  ctx: {
    conversations: [],
    connectionState: 'connected',
    backend: { id: 'real' },
    harnessStatus: { present: true },
    modelOptions: [{ id: 'provider::a' }],
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    shellAvailable: true,
    worktreeAvailable: false,
    approvalGateAvailable: false,
    setSessionMetadata: () => {},
    chooseNoProject: () => {},
    prefillWorkingDir: vi.fn(),
  },
}))
vi.mock('@/lib/working-dir', async (o) => ({
  ...(await o<object>()),
  // The last used folder is that of the project, and is not on the disk.
  fetchNewChatWorkingDir: async (isBeingCloned: (dir: string) => boolean) =>
    isBeingCloned('/w/web') ? '/w/web' : '/w/default',
}))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))
vi.mock('@/lib/conversations-context', async (o) => ({
  ...(await o<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./Composer', async (o) => ({
  ...(await o<object>()),
  Composer: (props: unknown) => {
    mocks.composer = props
    return null
  },
}))

import { ChatView } from './ChatView'

const composer = () => mocks.composer as ComposerProps
const chat: Conversation = {
  id: 'new',
  title: 'New chat',
  model: 'provider::a',
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  draft: true,
  workingDir: '/w/web',
}
const MODELS = ['a', 'b'].map((id) => ({
  id: `provider::${id}`,
  label: id,
})) as ModelOption[]
const seed = (state: string | null) =>
  seedChatProjectsForTests([
    {
      id: 'web',
      name: 'web',
      color: 'teal',
      folders: ['/w/web'],
      created_at_ms: 1,
      updated_at_ms: 1,
      ...(state
        ? {
            clone: {
              id: 'c1',
              url: '',
              path: '/w/web',
              state,
              revision: 1,
              heard_at: 1,
              started_at: 1,
            },
          }
        : {}),
    },
  ])

let root: Root
const onUpdateModel = vi.fn()
const onUpdateWorkingDir = vi.fn()
const show = (conversation: Conversation) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'real' } as ChatBackend}
          modelOptions={MODELS}
          catalogLoading={false}
          onUpdateModel={onUpdateModel}
          onUpdateThinkingLevel={vi.fn()}
          onUpdateWorkingDir={onUpdateWorkingDir}
          onAppendMessage={vi.fn()}
          onPatchMessage={vi.fn()}
          onCompactConversation={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  onUpdateModel.mockClear()
  onUpdateWorkingDir.mockClear()
  mocks.ctx.prefillWorkingDir.mockClear()
  setChatCapabilitiesForTests({ projects: true })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it.each(['running', 'failed', 'stopped'])(
  'a clone that is %s keeps back sending, not the choice of a model',
  async (state) => {
    seed(state)
    await show(chat)
    expect(composer().submitBlocked).toBe(true)
    expect(composer().blocked).toBe(false)
    await act(async () => {
      await composer().onModelChange?.('provider::b')
    })
    expect(onUpdateModel).toHaveBeenCalledWith('new', 'provider::b')
    await act(async () => seed(null))
    expect(composer().submitBlocked).toBe(false)
  },
)

it.each([
  ['running', '/w/web', 'web'],
  [null, '/w/default', undefined],
])(
  'puts a new chat into the project after a reload: clone %s',
  async (state, dir, awaits) => {
    seed(state)
    await show({ ...chat, workingDir: undefined })
    expect(mocks.ctx.prefillWorkingDir).toHaveBeenCalledExactlyOnceWith(
      'new',
      dir,
      awaits,
    )
  },
)

it('waits for the projects before it fills in a folder', async () => {
  await show({ ...chat, workingDir: undefined })
  expect(mocks.ctx.prefillWorkingDir).not.toHaveBeenCalled()
  await act(async () => seed('running'))
  expect(mocks.ctx.prefillWorkingDir).toHaveBeenCalledExactlyOnceWith(
    'new',
    '/w/web',
    'web',
  )
})

const filledIn = {
  ...chat,
  workingDirPrefilled: true,
  workingDirAwaits: 'web',
}

it.each([
  ['on screen', true],
  ['not on screen', false],
])(
  'the folder goes with its project while the chat is %s',
  async (_where, there) => {
    seed('failed')
    if (there) await show(filledIn)
    await act(async () => seedChatProjectsForTests([]))
    if (!there) await show(filledIn)
    expect(onUpdateWorkingDir).toHaveBeenCalledExactlyOnceWith('new', null)
  },
)

it('a folder somebody picked stays when its project goes', async () => {
  seed('failed')
  await show(chat)
  await act(async () => seedChatProjectsForTests([]))
  expect(onUpdateWorkingDir).not.toHaveBeenCalled()
})

it('the folder stays while the harness is away', async () => {
  seed('running')
  await show(filledIn)
  await act(async () => {
    setChatCapabilitiesForTests({ projects: false })
    seedChatProjectsForTests(null)
  })
  await act(async () => setChatCapabilitiesForTests({ projects: true }))
  await act(async () => seed('running'))
  expect(onUpdateWorkingDir).not.toHaveBeenCalled()
})
