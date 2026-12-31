// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ChatProject, ChatSettings } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { Conversation } from '@/types/chat'
import { seedChatProjectsForTests } from './use-chat-projects'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from './use-chat-settings'
import { useWorktreeChoice, type WorktreeChoice } from './use-worktree-choice'

const draft = { id: 'c', draft: true, workingDir: '/w/acme/web' }
const acme = (mode?: string) =>
  [
    { id: 'p', name: 'acme', folders: ['/w/acme'], worktree: { mode } },
  ] as unknown as ChatProject[]
const settings = (worktrees?: object) =>
  ({ descriptions: { agent_writes: true }, worktrees }) as ChatSettings
const can = { chatSettings: true, projects: true, createWorktrees: true }
const pick = vi.fn()

let root: Root
let seen: WorktreeChoice | undefined
const Probe = ({ chat }: { chat: Partial<Conversation> }) => {
  seen = useWorktreeChoice(chat as Conversation, pick)
  return null
}
const ask = async (chat: Partial<Conversation> = {}) => {
  await act(async () => root.render(<Probe chat={{ ...draft, ...chat }} />))
  return seen
}
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
  setChatCapabilitiesForTests(can)
  seedChatProjectsForTests(acme('inherit'))
  seedChatSettingsForTests(settings({ new_chats: false, from_remote: true }))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  resetChatSettingsForTests()
  vi.unstubAllGlobals()
})

it('shows what the settings say until the person picks', async () => {
  expect(await ask()).toMatchObject({ on: false, fromRemote: true })
  await act(async () => seedChatProjectsForTests(acme('on')))
  expect(seen?.on).toBe(true)
  expect((await ask({ pickedWorktree: false }))?.on).toBe(false)
  seen?.set(true)
  expect(pick).toHaveBeenCalledExactlyOnceWith('c', true)
})

it('is there only where a worktree can be made', async () => {
  for (const chat of [
    { draft: false },
    { parentId: 'parent' },
    { keepFolder: true },
    { noProject: true, workingDir: null },
    { workingDir: null },
  ])
    expect(await ask(chat)).toBeUndefined()
  // An IDE worker that is too old, then a harness that is.
  await act(async () =>
    setChatCapabilitiesForTests({ ...can, createWorktrees: false }),
  )
  expect(await ask()).toBeUndefined()
  await act(async () => {
    setChatCapabilitiesForTests(can)
    seedChatSettingsForTests(settings())
  })
  expect(await ask()).toBeUndefined()
})
