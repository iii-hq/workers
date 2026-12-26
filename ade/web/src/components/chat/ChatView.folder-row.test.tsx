// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { insertIntoComposer } from '@/lib/composer-insert'
import {
  resetFoldedGroups,
  setSectionHidden,
  toggleGroup,
} from '@/lib/context-groups'
import { saveKeepFolderRow } from '@/lib/folder-row'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { WorkingDirActivation } from '@/lib/working-dir'
import type { Conversation, Message } from '@/types/chat'
import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'

/**
 * The row above the composer (folder and branch) goes with the first
 * message, and everything in it is still one step away afterwards.
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  activate: null as unknown as (dir: string) => Promise<unknown>,
  phone: false,
  gone: () => {},
  controls: [
    {
      id: 'branch',
      placement: 'project' as const,
      path: 'ide/page.js',
      scope: 'ide',
      render: () => {
        useEffect(() => () => mocks.gone(), [])
        return (
          <button type="button" data-branch="">
            main
          </button>
        )
      },
    },
  ],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/backend/folders', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  listSavedFolders: async () => [
    { path: '/work/other', name: 'other', last_used_at: 1 },
  ],
  upsertSavedFolder: async (path: string) => ({
    path,
    name: path,
    last_used_at: 2,
  }),
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: (dir: string) => mocks.activate(dir),
  validateWorkspaceDir: async (path: string) => ({ ok: true, path }),
  fetchDefaultWorkingDir: async () => null,
  fetchNewChatWorkingDir: async () => null,
}))
vi.mock('@/lib/ui-slots', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useExtComposerControls: () => mocks.controls,
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
  useConversationsCtx: () => mocks.ctx,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const newChat: Conversation = {
  id: 's-1',
  title: 'New chat',
  model: MODEL,
  workingDir: '/work/repo',
  draft: true,
  started: false,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
const oldChat: Conversation = {
  ...newChat,
  draft: false,
  started: true,
  messages: [{ id: 'e1', role: 'user', content: 'Hello', createdAt: 1 }],
}

let root: Root
let host: HTMLDivElement
let commands: PageCommand[]
let patch: (change: (c: Conversation) => Conversation) => void
let picked: string[]

function Host({
  initial,
  backend,
}: {
  initial: Conversation
  backend: Partial<ChatBackend>
}) {
  const [chat, setChat] = useState(initial)
  patch = setChat
  return (
    <TooltipProvider>
      <ChatView
        conversation={chat}
        backend={{ id: 'real', ...backend } as unknown as ChatBackend}
        modelOptions={[{ id: MODEL, label: 'Astra' }]}
        catalogLoading={false}
        commands={
          {
            register: (rows) => {
              commands.push(...rows)
              return () => {
                commands = commands.filter((c) => !rows.includes(c))
              }
            },
          } as PageCommandsApi
        }
        onUpdateModel={() => {}}
        onUpdateThinkingLevel={() => {}}
        onUpdateWorkingDir={(_id, dir) => {
          if (dir) picked.push(dir)
          setChat((c) => ({ ...c, workingDir: dir }))
        }}
        onAppendMessage={(_id: string, message: Message) =>
          setChat((c) => ({ ...c, messages: [...c.messages, message] }))
        }
        onPatchMessage={() => {}}
        onCompactConversation={() => {}}
      />
    </TooltipProvider>
  )
}

/** All that was due within `ms`, by the test's clock and not the machine's. */
const settle = (ms = 400) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

async function open(chat: Conversation, backend: Partial<ChatBackend> = {}) {
  await act(async () => root.render(<Host initial={chat} backend={backend} />))
  await settle()
}

const row = () => host.querySelector('.composer-tray')
const editor = () => host.querySelector<HTMLElement>('.composer-editor')
const button = () =>
  host.querySelector<HTMLElement>('[aria-label^="folder and branch"]')
// The classic composer has a button for the two, the new one its options.
const popup = () =>
  document.querySelector<HTMLElement>(
    '[role="dialog"]:is([aria-label="Folder and branch"], [aria-label="Chat options"])',
  )
/** In the options the folder is one of the choices. */
const folderEntry = () =>
  [...(popup()?.querySelectorAll('button') ?? [])].find((row) =>
    row.textContent?.startsWith('Working directory'),
  )
const optionsButton = () =>
  host.querySelector<HTMLElement>('button[aria-label="Chat options"]')
const openPopup = async () => {
  await act(async () => (button() ?? optionsButton())?.click())
  await settle()
}
const folderNamed = (name: string) =>
  document.querySelector<HTMLElement>(`button[title="/work/${name}"]`)

async function send(text: string) {
  await act(async () => insertIntoComposer(text))
  await settle()
  await act(async () => editor()?.focus())
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  await settle()
}
async function run(id: string) {
  await act(async () => commands.find((c) => c.id === id)?.run?.())
  await settle()
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('reduced-motion')
      ? true
      : query.includes('max-width') === mocks.phone,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  // Lexical measures the caret of a focused editor; jsdom can't.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  Element.prototype.scrollIntoView ??= () => {}
  localStorage.clear()
  resetFoldedGroups()
  commands = []
  picked = []
  mocks.phone = false
  mocks.gone = vi.fn()
  mocks.activate = async (path) => ({ status: 'valid', path })
  let draftText: string | undefined
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draftText,
    setDraftText: (_id: string, text: string) => {
      draftText = text
    },
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    settleUnsentMessage: (_id: string, messageId: string) =>
      patch((c) => ({
        ...c,
        messages: c.messages.filter((m) => m.id !== messageId),
      })),
    setSessionMetadata: () => {},
    watchConversation: () => () => {},
    githubAvailable: false,
    ensureSession: async () =>
      patch((c) => ({ ...c, draft: false, hydrated: true })),
    shellAvailable: true,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('the folder row', () => {
  it('goes with the first message, and the text box stays the same one', async () => {
    let finish = () => {}
    await open(newChat, {
      queueMessage: async () => {},
      stream: async function* () {
        await new Promise<void>((resolve) => {
          finish = resolve
        })
      },
    })
    expect(row()?.querySelector('[data-branch]')).not.toBeNull()
    const box = editor()
    await send('Hello')
    expect(row()).toBeNull()
    expect(editor()).toBe(box)
    expect(document.activeElement).toBe(box)
    // A worktree still being made in it moves the chat, or says why not.
    expect(mocks.gone).not.toHaveBeenCalled()
    await act(async () => finish())
    await settle()
    expect(row()).toBeNull()
  })

  it('never shows between the new session and the message', async () => {
    let checked: (answer: WorkingDirActivation) => void = () => {}
    mocks.activate = () =>
      new Promise((resolve) => {
        checked = resolve
      })
    await open(newChat, { stream: async function* () {} })
    await send('Hello')
    // The session is there, the message waits for the folder's check.
    expect(row()).toBeNull()
    expect(button()).toBeNull()
    await act(async () => checked({ status: 'valid', path: '/work/repo' }))
    await settle()
    expect(row()).toBeNull()
  })

  it('comes back when the first message is refused', async () => {
    await open(newChat, {
      // biome-ignore lint/correctness/useYield: refused before anything arrives
      stream: async function* () {
        throw new Error('no room')
      },
      hasMessage: async () => false,
    })
    await send('Hello')
    expect(editor()?.textContent).toContain('Hello')
    expect(row()).not.toBeNull()
  })

  it('follows the chat, so it goes in a second window too', async () => {
    await open(newChat)
    expect(row()).not.toBeNull()
    await act(async () => patch(() => oldChat))
    expect(row()).toBeNull()
  })

  it('is not there while a chat still loads', async () => {
    await open({ ...newChat, draft: false, hydrated: false })
    expect(row()).toBeNull()
    expect(button()).toBeNull()
  })

  // Prevents: a list of folders that opens on its own and takes the caret.
  it('opens no picker by itself when it comes back', async () => {
    await open(newChat, {
      queueMessage: async () => {},
      stream: async function* () {},
    })
    await run('folder')
    expect(folderNamed('other')).not.toBeNull()
    await act(async () =>
      document.activeElement?.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Escape',
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    await settle()
    expect(folderNamed('other')).toBeNull()
    await send('On you go')
    expect(row()).toBeNull()
    await act(async () => saveKeepFolderRow(true))
    await settle()
    expect(row()).not.toBeNull()
    expect(folderNamed('other')).toBeNull()
  })

  it('stays with the setting', async () => {
    await open(oldChat)
    expect(row()).toBeNull()
    await act(async () => saveKeepFolderRow(true))
    expect(row()).not.toBeNull()
    expect(button()).toBeNull()
  })

  it('comes back when the folder is gone, and goes once one is picked', async () => {
    mocks.activate = async (path) =>
      path === '/work/repo'
        ? { status: 'recovered', path: '/work/main' }
        : { status: 'valid', path }
    await open(oldChat)
    expect(row()?.textContent).toContain(
      'repo is gone. The chat works here now.',
    )
    await run('folder')
    await act(async () => folderNamed('other')?.click())
    await settle()
    expect(picked.at(-1)).toBe('/work/other')
    expect(row()).toBeNull()
  })

  // Prevents: a chat that goes on in another folder without a word.
  it('says so when the folder is found gone by a message', async () => {
    await open(oldChat, {
      queueMessage: async () => {},
      stream: async function* () {},
    })
    mocks.activate = async (path) =>
      path === '/work/repo'
        ? { status: 'recovered', path: '/work/main' }
        : { status: 'valid', path }
    await send('On you go')
    expect(row()?.textContent).toContain(
      'repo is gone. The chat works here now.',
    )
    await send('Fine')
    expect(row()).toBeNull()
  })

  it("comes back when the folder can't be reached", async () => {
    mocks.activate = async (path) => ({ status: 'unavailable', path })
    await open(oldChat)
    expect(row()?.textContent).toContain("This folder can't be reached.")
  })
})

describe('once the row is gone, with a Context pane', () => {
  const pane = () =>
    host.querySelector<HTMLElement>('aside[aria-label="Context pane"]')
  const closed = () => pane()?.hasAttribute('data-collapsed')
  const picker = () =>
    document.querySelector<HTMLElement>(
      '[role="dialog"][aria-label="Choose a folder"]',
    )
  const closePane = () =>
    localStorage.setItem(
      'iii:page-sidebar:v1:console:chat:aside',
      JSON.stringify({ collapsed: true }),
    )

  // Prevents: a started chat that shows its folder nowhere.
  it('has the folder button while the pane is closed', async () => {
    closePane()
    await open(oldChat)
    // The new composer lists the two in its options, which name the folder.
    if (button()) {
      expect(button()?.getAttribute('aria-label')).toContain('/work/repo')
      // It may give way in a narrow composer: the pane has the folder.
      expect(button()?.hasAttribute('data-folder-in-pane')).toBe(true)
    }
    await openPopup()
    expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
  })

  // Prevents: a worktree that is made, and a chat that never moves there.
  it("never drops a worker's control that is at work", async () => {
    await open(oldChat)
    await act(async () => toggleGroup('project'))
    await act(async () =>
      [...(pane()?.querySelectorAll<HTMLElement>('[role="tab"]') ?? [])]
        .find((tab) => tab.textContent?.includes('Side chat'))
        ?.click(),
    )
    await settle()
    // Under the side chat, out of sight.
    expect(pane()?.querySelector('.hidden [data-branch]')).not.toBeNull()
    // The folder isn't in sight there.
    expect(mocks.gone).not.toHaveBeenCalled()
    await openPopup()
    expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
  })

  it("nor one behind the composer's button, once the pane opens", async () => {
    closePane()
    await open(oldChat)
    await openPopup()
    expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
    await run('folder')
    await settle()
    expect(closed()).toBe(false)
    // Out of sight, wherever this composer had it.
    const kept = [...host.ownerDocument.querySelectorAll('[data-branch]')]
    expect(kept.filter((each) => !each.closest('[hidden], .hidden'))).toEqual([
      pane()?.querySelector('[data-branch]'),
    ])
    expect(mocks.gone).not.toHaveBeenCalled()
  })

  it('has no folder button in the composer', async () => {
    await open(oldChat)
    expect(pane()?.textContent).toContain('/work')
    expect(button()).toBeNull()
  })

  it('the palette opens the folder picker in the pane', async () => {
    await open(oldChat)
    await run('folder')
    expect(picker()).not.toBeNull()
    await act(async () => folderNamed('other')?.click())
    await settle()
    expect(picked).toEqual(['/work/other'])
    // Asked once, opened once; asked again, it opens again.
    expect(picker()).toBeNull()
    await run('folder')
    expect(picker()).not.toBeNull()
  })

  it('opens the pane first when it was closed, and its folded section', async () => {
    closePane()
    toggleGroup('project')
    await open(oldChat)
    expect(closed()).toBe(true)
    await run('folder')
    await settle()
    expect(closed()).toBe(false)
    expect(picker()).not.toBeNull()
  })

  it('goes to the branch in the pane', async () => {
    closePane()
    await open(oldChat)
    await run('branch')
    await settle()
    expect(closed()).toBe(false)
    expect(document.activeElement?.hasAttribute('data-branch')).toBe(true)
    expect(pane()?.contains(document.activeElement)).toBe(true)
  })

  it('opens the drawer in a narrow window', async () => {
    const measured = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue(new DOMRect(0, 0, 430, 600))
    await open(oldChat)
    expect(pane()?.getAttribute('data-drawer')).toBe('closed')
    await run('folder')
    await settle()
    expect(pane()?.getAttribute('data-drawer')).toBe('open')
    expect(picker()).not.toBeNull()
    measured.mockRestore()
  })

  it('opens the drawer on a phone', async () => {
    mocks.phone = true
    await open(oldChat)
    await run('folder')
    await settle()
    expect(document.querySelector('[data-side-panel-phone]')).not.toBeNull()
    expect(folderNamed('other')).not.toBeNull()
  })

  it('a phone goes to the branch in its drawer', async () => {
    mocks.phone = true
    await open(oldChat)
    await run('branch')
    await settle()
    const drawer = document.querySelector('[data-side-panel-phone]')
    expect(drawer?.contains(document.activeElement)).toBe(true)
    expect(document.activeElement?.hasAttribute('data-branch')).toBe(true)
    // Closed, it keeps a control that is making a worktree.
    await act(async () =>
      drawer
        ?.querySelector<HTMLElement>('[aria-label="Close the context pane"]')
        ?.click(),
    )
    await settle()
    expect(drawer?.closest('[hidden]')).not.toBeNull()
    expect(mocks.gone).not.toHaveBeenCalled()
    // A browser takes the focus from what is hidden, and gives it none.
    // jsdom does neither.
    await act(async () => (document.activeElement as HTMLElement).blur())
    const focused: boolean[] = []
    drawer
      ?.querySelector('[data-branch]')
      ?.addEventListener('focus', (event) =>
        focused.push((event.target as Element).closest('[hidden]') === null),
      )
    await run('branch')
    await settle()
    expect(focused).toEqual([true])
  })
})

it('a chat without a Context pane has the folder button', async () => {
  if (mocks.ctx) mocks.ctx.conversationLoadErrors = { 's-1': 'timed out' }
  await open({ ...newChat, draft: false })
  expect(row()).toBeNull()
  expect(host.querySelector('aside[aria-label="Context pane"]')).toBeNull()
  // The classic composer's only way to it, so it stays at any width.
  if (button())
    expect(button()?.hasAttribute('data-folder-in-pane')).toBe(false)
  await openPopup()
  expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
})

describe('once the row is gone, with the Project section hidden', () => {
  beforeEach(() => setSectionHidden('project', true))

  it('its folder list and its branch are behind one button', async () => {
    await open(oldChat)
    await openPopup()
    expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
    await act(async () => folderEntry()?.click())
    await settle()
    await act(async () => folderNamed('other')?.click())
    await settle()
    expect(picked).toEqual(['/work/other'])
  })

  // Prevents: a second list, opened by the row that is out of sight.
  it('the palette opens one list after the row has gone', async () => {
    await open(newChat, {
      queueMessage: async () => {},
      stream: async function* () {},
    })
    await send('On you go')
    expect(row()).toBeNull()
    await run('folder')
    expect(
      document.querySelectorAll('button[title="/work/other"]'),
    ).toHaveLength(1)
    expect(popup()?.contains(folderNamed('other'))).toBe(true)
  })

  it('the palette opens them by name', async () => {
    await open(oldChat)
    await run('folder')
    expect(popup()?.contains(document.activeElement)).toBe(true)
    expect(document.activeElement?.tagName).toBe('INPUT')
    await run('branch')
    expect(document.activeElement?.hasAttribute('data-branch')).toBe(true)
  })

  it("can't be changed while the agent works, and says so", async () => {
    await open({ ...oldChat, status: 'working' })
    await openPopup()
    expect(popup()?.textContent).toMatch(
      /can't be changed while the agent works\./i,
    )
    await act(async () => folderEntry()?.click())
    await settle()
    expect(folderNamed('other')).toBeNull()
    const change = commands.find((c) => c.id === 'folder')
    expect(change?.enabled?.()).toBe(false)
  })

  it('a phone has both in its sheet', async () => {
    mocks.phone = true
    await open(oldChat)
    expect(button()).toBeNull()
    await act(async () =>
      host
        .querySelector<HTMLElement>(
          '[aria-label="attach files, model and settings"]',
        )
        ?.click(),
    )
    await settle()
    const sheet = document.querySelector('[role="dialog"]')
    expect(sheet?.textContent).toContain('Working directory')
    expect(sheet?.querySelector('[data-branch]')).not.toBeNull()
    // Another page of it, or closed: a control that is making a worktree stays.
    const press = async (what: string) => {
      await act(async () =>
        [...(sheet?.querySelectorAll('button') ?? [])]
          .find((each) => each.textContent?.includes(what))
          ?.click(),
      )
      await settle()
    }
    await press('Working directory')
    expect(
      sheet?.querySelector('[aria-label="Back to chat settings"]'),
    ).not.toBeNull()
    await press('Close')
    expect(sheet?.closest('[hidden]')).not.toBeNull()
    expect(mocks.gone).not.toHaveBeenCalled()
  })
})

it('the palette opens the chat options, where the composer has them', async () => {
  await open(oldChat)
  const command = commands.find((c) => c.id === 'options')
  expect(command?.title).toBe(optionsButton() ? 'Chat options' : undefined)
  if (!command) return
  await run('options')
  expect(popup()?.textContent).toContain('Agent')
})

describe('a chat on a harness without agent profiles', () => {
  beforeEach(() => {
    setChatCapabilitiesForTests({ harnesses: true })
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
  })
  afterEach(() => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
  })
  const chat: Conversation = { ...oldChat, harness: 'claude-code' }
  const command = () => commands.find((c) => c.id === 'options')

  it('has no chat options when there is nothing to list', async () => {
    await open(chat)
    expect(optionsButton()).toBeNull()
    expect(command()).toBeUndefined()
  })

  it('has them for the memory, or for the folder without a pane', async () => {
    const shown = () => {
      expect(optionsButton() !== null).toBe(command() !== undefined)
      return optionsButton() !== null
    }
    await open(oldChat)
    // The classic composer never has them.
    if (!shown()) return
    if (mocks.ctx) mocks.ctx.memoryAvailable = true
    await act(async () => patch(() => chat))
    expect(shown()).toBe(true)
    if (mocks.ctx) mocks.ctx.memoryAvailable = false
    await act(async () => patch(() => ({ ...chat })))
    expect(shown()).toBe(false)
    await act(async () => setSectionHidden('project', true))
    expect(shown()).toBe(true)
  })
})
