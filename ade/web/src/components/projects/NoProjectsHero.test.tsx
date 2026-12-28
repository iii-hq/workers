// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  ctx: vi.fn(),
  folders: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: mocks.ctx,
}))
vi.mock('@/lib/backend/folders', () => ({ listSavedFolders: mocks.folders }))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so the seeded projects stand.
  getIiiClient: () => new Promise(() => {}),
}))

import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { onPaletteOpenRequest } from '@/lib/palette/open-request'
import { OrNoProjects } from './NoProjectsHero'

let root: Root
const chooseNoProject = vi.fn()
const mount = async (chat: object = { draft: true }) => {
  mocks.ctx.mockReturnValue({
    shellAvailable: true,
    backend: { id: 'real' },
    conversations: [{ id: 'chat', ...chat }],
    chooseNoProject,
  })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(<OrNoProjects chatId="chat">The usual page</OrNoProjects>),
  )
}
const button = (name: string) =>
  [...document.querySelectorAll('button')].find((b) => b.textContent === name)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  chooseNoProject.mockReset()
  mocks.folders.mockResolvedValue([])
  setChatCapabilitiesForTests({ projects: true })
  seedChatProjectsForTests([])
})
afterEach(async () => {
  await act(async () => root.unmount())
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('offers to add a project or to start without one', async () => {
  const requested = vi.fn()
  const off = onPaletteOpenRequest(requested)
  await mount()
  await act(async () => button('Add project')?.click())
  expect(requested).toHaveBeenCalledWith({
    page: 'add-project',
    chatId: 'chat',
  })
  await act(async () => button('Start without a project')?.click())
  expect(chooseNoProject).toHaveBeenCalledWith('chat')
  off()
})

it('is gone once there is a folder, or "No project" was taken', async () => {
  mocks.folders.mockResolvedValue([{ path: '/w', name: 'w', last_used_at: 1 }])
  await mount()
  expect(button('Add project')).toBeUndefined()
  await act(async () => root.unmount())
  mocks.folders.mockResolvedValue([])
  await mount()
  expect(button('Add project')).toBeDefined()
  await act(async () => root.unmount())
  await mount({ draft: true, noProject: true })
  expect(button('Add project')).toBeUndefined()
})
