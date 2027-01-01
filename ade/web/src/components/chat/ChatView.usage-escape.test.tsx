// @vitest-environment jsdom
import { act, useCallback, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { AccountFamily } from '@/lib/account-limits'
import type { ChatBackend } from '@/lib/backend'
import type { RegisteredPageCommand } from '@/lib/page-commands'
import type { Conversation } from '@/types/chat'
import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'

/* Escape with the usage limits open, by the keys and the commands the chat
   really registers. */

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
// Connected, as the composer wants it.
const CONNECTED = vi.hoisted(() => ({
  conversations: [],
  connectionState: 'connected',
  harnessStatus: {
    present: true,
    loading: false,
    installing: false,
    error: null,
  },
  getDraftText: () => undefined,
  setDraftText: () => {},
  getDraftAttachments: () => undefined,
  setDraftAttachments: () => {},
  settleUnsentMessage: () => {},
  shellAvailable: false,
  worktreeAvailable: false,
  memoryAvailable: false,
  approvalGateAvailable: false,
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => CONNECTED,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))
const FAMILY: AccountFamily = {
  id: 'garden',
  name: 'Garden',
  owner: null,
  runs: [],
  defaultAccount: null,
  accounts: [],
  failed: false,
}
vi.mock('@/hooks/use-usage-limits', () => ({
  useUsageLimits: () => {
    const [open, setOpen] = useState(true)
    return {
      shown: open ? { family: FAMILY, reading: false, failedAt: null } : null,
      open: null,
      pending: false,
      close: useCallback(() => setOpen(false), []),
    }
  },
}))

import { createKeyDispatcher } from '@/hooks/use-keybindings'
import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const working: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: MODEL,
  started: true,
  hydrated: true,
  status: 'working',
  messages: [{ id: 'e1', role: 'assistant', content: 'Well…', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

let root: Root
let host: HTMLDivElement
let commands: PageCommand[]

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  commands = []
  host = document.body.appendChild(document.createElement('div'))
  host.dataset.workspacePaneId = 'pane'
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

// Prevents: one Escape that ends the running answer and leaves the panel open.
it('closes the usage limits first, and stops the agent with the next one', async () => {
  const abortRun = vi.fn(async () => {})
  const noop = vi.fn()
  const register: PageCommandsApi['register'] = (rows) => {
    commands.push(...rows)
    return () => {
      commands = commands.filter((command) => !rows.includes(command))
    }
  }
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={working}
          backend={{ id: 'mock', abortRun } as unknown as ChatBackend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          commands={{ register } as PageCommandsApi}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  const keys = createKeyDispatcher(
    () => ({}),
    'other',
    () =>
      commands.map(
        (command): RegisteredPageCommand => ({
          key: command.id,
          pageId: 'chat',
          source: 'page',
          paneId: 'pane',
          bindings: command.shortcut === 'Escape' ? ['Escape'] : [],
          command,
        }),
      ),
  )
  // The composer is there a moment after the chat. React draws once `act` is
  // over, so each look is outside of it.
  const find = () => host.querySelector<HTMLElement>('[data-lexical-editor]')
  for (let n = 0; n < 100 && !find(); n++) await settle()
  const editor = find()
  if (!editor) throw new Error(`the chat shows no editor: ${host.innerHTML}`)
  editor.addEventListener('keydown', keys.onKeyDown)
  const pressEscape = () =>
    act(async () => {
      editor.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Escape',
          code: 'Escape',
          bubbles: true,
          cancelable: true,
        }),
      )
    })
  const panel = () => host.querySelector('[data-usage-limits]')
  expect(panel()).not.toBeNull()
  await pressEscape()
  await settle()
  expect(panel()).toBeNull()
  expect(abortRun).not.toHaveBeenCalled()
  await pressEscape()
  await settle()
  expect(abortRun).toHaveBeenCalledOnce()
})
