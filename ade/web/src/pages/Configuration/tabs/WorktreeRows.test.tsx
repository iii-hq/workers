// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'

const engine = vi.hoisted(() => ({
  set: vi.fn<(patch: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: { patch?: unknown }) => {
      if (fn === 'harness::chat-settings::set')
        return engine.set(payload?.patch)
      throw new Error('no engine in tests')
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { WorktreeRows } from './WorktreeRows'

let root: Root
let host: HTMLDivElement
const seed = (worktrees?: unknown) =>
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    ...(worktrees ? { worktrees } : {}),
  })
const toggle = (label: string) =>
  host.querySelector<HTMLElement>(`[role="switch"][aria-label="${label}"]`)
const NEW_CHATS = 'New chats in their own worktree'
const REMOTE = 'Start worktrees from the remote'

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({ chatSettings: true })
  engine.set.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <WorktreeRows />
      </TooltipProvider>,
    ),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetChatSettingsForTests()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

it('shows nothing on a harness without the setting', async () => {
  await act(async () => seed())
  expect(host.textContent).toBe('')
})

it('turns worktrees on, and only then offers the remote', async () => {
  await act(async () => seed({ new_chats: false, from_remote: true }))
  expect(toggle(REMOTE)).toBeNull()
  engine.set.mockResolvedValue({
    settings: { worktrees: { new_chats: true, from_remote: true } },
  })
  await act(async () => toggle(NEW_CHATS)?.click())
  expect(engine.set).toHaveBeenCalledWith({ worktrees: { new_chats: true } })
  expect(toggle(NEW_CHATS)?.getAttribute('aria-checked')).toBe('true')
  expect(toggle(REMOTE)?.getAttribute('aria-checked')).toBe('true')
})

it('goes back and says why when it was not saved', async () => {
  await act(async () => seed({ new_chats: true, from_remote: true }))
  engine.set.mockRejectedValue(new Error('read only'))
  await act(async () => toggle(REMOTE)?.click())
  expect(toggle(REMOTE)?.getAttribute('aria-checked')).toBe('true')
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(
    'Not saved: read only',
  )
})
