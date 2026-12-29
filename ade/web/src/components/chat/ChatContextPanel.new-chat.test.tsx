// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'

const engine = vi.hoisted(() => ({ calls: [] as [string, unknown][] }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string, payload: unknown) => {
      engine.calls.push([id, payload])
      return { exit_code: 1, stdout: '', items: [] }
    },
    addConnectionStateListener: () => () => {},
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { ChatContextPanel } from './ChatContextPanel'

const chat: Conversation = {
  id: 'main',
  title: 'main',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  workingDir: '/work/repo.chat-1',
}

let root: Root
let host: HTMLDivElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

async function openFolderMenu(onNewChatHere?: () => void) {
  await act(async () => {
    root.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={chat}
          conversations={[chat]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={vi.fn()}
          onOpenConversation={vi.fn()}
          onNewChatHere={onNewChatHere}
          shellAvailable
          githubAvailable={false}
        />
      </TooltipProvider>,
    )
  })
  const row = host.querySelector<HTMLElement>(
    '[aria-label="Folder /work/repo.chat-1"]',
  )
  await act(async () => {
    row?.dispatchEvent(
      new MouseEvent('mousedown', { bubbles: true, button: 0 }),
    )
    row?.click()
  })
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
}

it("opens a new chat in this chat's folder from the folder's menu", async () => {
  const onNewChatHere = vi.fn()
  const items = await openFolderMenu(onNewChatHere)
  const item = items.find((i) => i.textContent === 'New chat in this folder')
  await act(async () => item?.click())
  expect(onNewChatHere).toHaveBeenCalledOnce()
})

it('leaves it out where a new chat cannot be opened', async () => {
  const items = await openFolderMenu()
  expect(items.map((i) => i.textContent)).toEqual([
    'Open in terminal',
    'Copy path',
  ])
})
