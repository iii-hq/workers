// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ScreenOption } from '@/components/workspace/use-screen-options'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  ctx: {} as Record<string, unknown>,
  upsert: vi.fn(async () => {}),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.ctx,
}))
vi.mock('@/lib/backend/folders', async (original) => ({
  ...(await original<typeof import('@/lib/backend/folders')>()),
  upsertSavedFolder: mocks.upsert,
}))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))

import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { onProjectChatRequest } from '@/lib/chat-requests'
import { project } from './add-project-test-engine'
import { useAddProjectHost } from './use-add-project-host'

const chat = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...more,
})
const draft = (more: Partial<Conversation> = {}) =>
  chat('draft', { draft: true, ...more })
const web = project('web', '/w/web')

const props = {
  live: true,
  openScreen: vi.fn(),
  openChat: vi.fn(),
  openWorker: vi.fn(),
  onClose: vi.fn(),
  onExit: vi.fn(),
}
let root: Root
let given: ReturnType<typeof useAddProjectHost>
let chatId: string | undefined
let screenOptions: ScreenOption[] = []
const requested = vi.fn()
let off = () => {}

function Host() {
  given = useAddProjectHost({ ...props, chatId, screenOptions })
  return null
}
const show = (conversations: Conversation[], active = conversations[0]) =>
  act(async () => {
    mocks.ctx = { conversations, active, shellAvailable: true }
    root.render(<Host key="host" />)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  chatId = 'draft'
  screenOptions = []
  setChatCapabilitiesForTests({ projects: true, chatSettings: true })
  seedChatProjectsForTests([web])
  off = onProjectChatRequest(requested)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  off()
  seedChatProjectsForTests(null)
  resetChatSettingsForTests()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

describe('a late answer', () => {
  it('moves the chat it was asked for', async () => {
    await show([draft()])
    const isCurrent = given.host.captureProjectOpen()
    // The palette has closed, and the usual folder was filled in.
    chatId = undefined
    await show([draft({ workingDir: '/w/usual', workingDirPrefilled: true })])
    expect(isCurrent()).toBe(true)
  })

  it('doesn’t move one whose project was picked meanwhile', async () => {
    await show([draft()])
    const isCurrent = given.host.captureProjectOpen()
    chatId = undefined
    await show([draft({ workingDir: '/w/api' })])
    expect(isCurrent()).toBe(false)
    // And back again: the person has decided all the same.
    await show([draft()])
    expect(isCurrent()).toBe(false)
  })

  it.each([
    ['on screen', undefined],
    ['behind another chat', 'other'],
  ])(
    'leaves the unsent chat %s alone, which a new one would be',
    async (_where, shown) => {
      chatId = undefined
      const active = shown ? chat(shown) : undefined
      const all = (first: Conversation) => (active ? [active, first] : [first])
      await show(all(draft()), active)
      const isCurrent = given.host.captureProjectOpen()
      expect(isCurrent()).toBe(true)
      await show(all(draft({ workingDir: '/w/api' })), active)
      expect(isCurrent()).toBe(false)
    },
  )

  it('leaves an unsent chat alone that came while it waited', async () => {
    chatId = undefined
    const [sent, api] = [chat('sent'), draft({ workingDir: '/w/api' })]
    await show([sent])
    const isCurrent = given.host.captureProjectOpen()
    expect(isCurrent()).toBe(true)
    await show([api, sent], api)
    await show([api, sent], sent)
    expect(isCurrent()).toBe(false)

    // Another one in front of the one it was for.
    await show([draft(), sent], sent)
    const again = given.host.captureProjectOpen()
    await show([chat('second', { draft: true }), draft(), sent], sent)
    expect(again()).toBe(false)
  })

  it('counts the same chat for every way in', async () => {
    chatId = undefined
    await show([draft()])
    const fromShortcut = given.host.captureProjectOpen()
    chatId = 'draft'
    await show([draft()])
    const fromList = given.host.captureProjectOpen()
    expect(fromShortcut()).toBe(false)
    expect(fromList()).toBe(true)
  })

  it('doesn’t move one another project was asked for later', async () => {
    await show([draft()])
    const first = given.host.captureProjectOpen()
    const second = given.host.captureProjectOpen()
    expect(first()).toBe(false)
    expect(second()).toBe(true)
  })

  it('opens nothing for somebody in another chat, or for a chat that was sent', async () => {
    await show([draft(), chat('other')])
    const isCurrent = given.host.captureProjectOpen()
    await show([draft(), chat('other')], chat('other'))
    expect(isCurrent()).toBe(false)
    await show([draft()])
    const again = given.host.captureProjectOpen()
    await show([chat('draft')])
    expect(again()).toBe(false)
  })
})

describe('where it leads', () => {
  it('a new project takes the chat it was picked for', async () => {
    await show([draft()])
    given.host.openProject(web, '/w/web')
    expect(props.openScreen).toHaveBeenCalledWith('chat')
    expect(requested).toHaveBeenCalledWith({
      folder: '/w/web',
      chatId: 'draft',
    })
  })

  it('one that is there opens its latest chat, or takes the chat', async () => {
    const chats = [
      chat('old', { workingDir: '/w/web', updatedAt: 1 }),
      chat('new', { workingDir: '/w/web/src', updatedAt: 5 }),
      chat('sub', { workingDir: '/w/web', updatedAt: 9, parentId: 'new' }),
      chat('else', { workingDir: '/w/api', updatedAt: 9 }),
    ]
    chatId = undefined
    await show(chats)
    given.host.openExistingProject(web)
    expect(props.openChat).toHaveBeenCalledWith('new')
    chatId = 'draft'
    await show([draft(), ...chats])
    given.host.openExistingProject(web)
    expect(requested).toHaveBeenCalledWith({
      folder: '/w/web',
      chatId: 'draft',
    })
  })

  it('a folder is saved, then opened, on a harness without projects', async () => {
    chatId = undefined
    await show([chat('a')])
    await given.host.openFolder('/w/new')
    expect(mocks.upsert).toHaveBeenCalledWith('/w/new')
    expect(requested).toHaveBeenCalledWith({
      folder: '/w/new',
      chatId: undefined,
    })
  })

  it.each(['ide', 'harness', 'github'])(
    'setting up goes to the worker %s, which can be added there',
    async (worker) => {
      screenOptions = [{ value: 'connections', label: 'Connections' } as never]
      await show([draft()])
      given.host.openWorkerSetup(worker)
      expect(props.onClose).toHaveBeenCalled()
      expect(props.openWorker).toHaveBeenCalledWith(worker)
      expect(props.openScreen).not.toHaveBeenCalled()
    },
  )

  it('signing in goes to the page of a service that runs', async () => {
    setChatCapabilitiesForTests({
      repositorySources: [{ worker: 'github', canList: true, canSearch: true }],
    })
    screenOptions = [{ value: 'page', source: 'github', label: 'GitHub' }].map(
      (option) => option as never,
    )
    await show([draft()])
    given.host.openWorkerSetup('github')
    expect(props.openScreen).toHaveBeenCalledWith('page')
    expect(props.openWorker).not.toHaveBeenCalled()
  })
})

it('knows where projects go and where the chat on screen is', async () => {
  await act(async () =>
    seedChatSettingsForTests({
      descriptions: { agent_writes: true },
      projects_folder: '~/code',
    }),
  )
  await show([chat('a', { workingDir: '/w/web/src' })])
  expect(given.host).toMatchObject({
    projectsFolder: '~/code',
    currentProjectCwd: '/w/web',
    canBrowse: true,
  })
})
