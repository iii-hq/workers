// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import {
  resetFoldedGroups,
  setSectionHidden,
  toggleGroup,
} from '@/lib/context-groups'
import { lostFolderOf, lostFolderPatch } from '@/lib/lost-folder'
import type { WorkingDirActivation } from '@/lib/working-dir'
import type { Conversation, Message } from '@/types/chat'
import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'

/**
 * The row above the composer (folder and branch) goes with the first
 * message. The chat keeps its folder then; the branch is in the pane.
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
let current: Conversation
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
  current = chat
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
    setSessionMetadata: (_id: string, change: Record<string, unknown>) =>
      patch((c) => ({
        ...c,
        sessionMetadata: { ...c.sessionMetadata, ...change },
      })),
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
  // Prevents: a chat that iii put into another folder, and no way to choose
  // one, because somebody looked at another chat first.
  it.each([
    ['the default folder', '/work/main'],
    ['no folder', null],
  ])(
    'still asks after a reload, or on another device, in %s',
    async (_, path) => {
      // Only the lost one: the folder the chat is moved to is there.
      mocks.activate = async (dir) =>
        dir === '/work/repo'
          ? { status: 'recovered', path }
          : { status: 'valid', path: dir }
      await open(oldChat)
      const said = row()?.textContent
      expect(said).toContain('repo is gone.')
      await act(async () => root.unmount())
      root = createRoot(host)
      localStorage.clear()
      mocks.activate = async (dir) => ({ status: 'valid', path: dir })
      await open({ ...current, workingDir: path ?? undefined })
      expect(row()?.textContent).toContain('repo is gone.')
      await run('folder')
      await act(async () => folderNamed('other')?.click())
      await settle()
      expect(picked.at(-1)).toBe('/work/other')
      expect(row()).toBeNull()
    },
  )

  it('asks again when the message that went on was refused', async () => {
    mocks.activate = async (dir) =>
      dir === '/work/repo'
        ? { status: 'recovered', path: '/work/main' }
        : { status: 'valid', path: dir }
    await open(oldChat, {
      // biome-ignore lint/correctness/useYield: refused before anything arrives
      stream: async function* () {
        throw new Error('no room')
      },
      hasMessage: async () => false,
    })
    expect(row()?.textContent).toContain('repo is gone.')
    await send('Go on')
    expect(editor()?.textContent).toContain('Go on')
    expect(row()?.textContent).toContain('repo is gone.')
  })

  // Prevents: a row that is back weeks later, although the chat went on there.
  it('asks no more once the chat went on, from another device too', async () => {
    const chat = {
      ...oldChat,
      workingDir: '/work/main',
      sessionMetadata: lostFolderPatch('s-1', {
        dir: '/work/main',
        message: 'repo is gone. The chat works here now.',
        at: 1,
      }),
    }
    await open(chat)
    expect(row()?.textContent).toContain('repo is gone.')
    await act(async () =>
      patch((c) => ({
        ...c,
        messages: [
          ...c.messages,
          { id: 'e2', role: 'user', content: 'Go on', createdAt: 2 },
        ],
      })),
    )
    expect(row()).toBeNull()
    await act(async () =>
      patch((c) => ({
        ...c,
        messages: [
          ...c.messages,
          { id: 'e3', role: 'assistant', content: 'Done', createdAt: 3 },
        ],
      })),
    )
    expect(lostFolderOf(current)).toBeNull()
    // Settled, it says nothing about what happens to that folder later.
    mocks.activate = async (dir) => ({ status: 'unavailable', path: dir })
    await act(async () => patch((c) => ({ ...c, workingDir: undefined })))
    await act(async () => patch((c) => ({ ...c, workingDir: '/work/main' })))
    await settle()
    expect(row()?.textContent).toContain("This folder can't be reached.")
  })

  // Prevents: no row at all, when the folder is checked before the chat is read.
  it('asks too when the folder is found gone before the messages are there', async () => {
    mocks.activate = async (dir) =>
      dir === '/work/repo'
        ? { status: 'recovered', path: '/work/main' }
        : { status: 'valid', path: dir }
    await open({ ...oldChat, hydrated: false, messages: [] })
    await act(async () =>
      patch((c) => ({
        ...c,
        hydrated: true,
        messages: [...oldChat.messages, ...c.messages],
      })),
    )
    expect(row()?.textContent).toContain('repo is gone.')
  })

  // Prevents: a chat left while its message goes out, and the question with it.
  it('remembers it until the message that went on is answered', async () => {
    mocks.activate = async (dir) =>
      dir === '/work/repo'
        ? { status: 'recovered', path: '/work/main' }
        : { status: 'valid', path: dir }
    await open(oldChat, {
      // biome-ignore lint/correctness/useYield: on its way for as long as the test runs
      stream: async function* () {
        await new Promise(() => {})
      },
    })
    await send('Go on')
    expect(row()).toBeNull()
    expect(lostFolderOf(current)?.dir).toBe('/work/main')
  })

  it('a check that fails for a moment answers for nobody', async () => {
    const lost = {
      dir: '/work/main',
      message: 'repo is gone. The chat works here now.',
      at: 1,
    }
    mocks.activate = async (dir) => ({ status: 'unavailable', path: dir })
    await open({
      ...oldChat,
      workingDir: '/work/main',
      sessionMetadata: lostFolderPatch('s-1', lost),
    })
    expect(row()?.textContent).toContain('repo is gone.')
    expect(lostFolderOf(current)).toEqual(lost)
  })

  it('without any folder it asks until one is picked', async () => {
    mocks.activate = async () => ({ status: 'recovered', path: null })
    await open(oldChat, {
      queueMessage: async () => {},
      stream: async function* () {},
    })
    await send('Go on')
    expect(row()?.textContent).toContain('repo is gone. Choose a folder.')
  })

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
  const closePane = () =>
    localStorage.setItem(
      'iii:page-sidebar:v1:console:chat:aside',
      JSON.stringify({ collapsed: true }),
    )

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
    expect(mocks.gone).not.toHaveBeenCalled()
  })

  // The folder is chosen before the first message, and nowhere after it.
  it.each([
    ['a desktop', false],
    ['a phone', true],
  ])('%s offers no other folder', async (_, phone) => {
    mocks.phone = phone
    await open(oldChat)
    expect(commands.find((c) => c.id === 'folder')).toBeUndefined()
    if (phone) {
      await act(async () =>
        host
          .querySelector<HTMLElement>(
            '[aria-label="attach files, model and settings"]',
          )
          ?.click(),
      )
      await settle()
      const sheet = document.querySelector('[role="dialog"]')
      expect(sheet?.textContent).toContain('Attach files')
      expect(sheet?.textContent).not.toContain('Working directory')
      expect(sheet?.querySelector('[data-branch]')).toBeNull()
    } else {
      expect(pane()?.textContent).toContain('/work')
    }
    expect(folderNamed('other')).toBeNull()
  })

  it('goes to the branch in the pane, closed and folded before', async () => {
    closePane()
    toggleGroup('project')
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
    await run('branch')
    await settle()
    expect(pane()?.getAttribute('data-drawer')).toBe('open')
    expect(document.activeElement?.hasAttribute('data-branch')).toBe(true)
    measured.mockRestore()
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

it('a chat started without a folder gets one in the pane, and keeps it', async () => {
  await open({ ...oldChat, workingDir: undefined })
  expect(row()).toBeNull()
  const choose = () =>
    [...host.querySelectorAll<HTMLElement>('button')].find(
      (each) => each.textContent === 'Choose a folder',
    )
  await act(async () => choose()?.click())
  await settle()
  await act(async () => folderNamed('other')?.click())
  await settle()
  expect(picked).toEqual(['/work/other'])
  expect(choose()).toBeUndefined()
  expect(row()).toBeNull()
})

it('with the Project section hidden, the palette has no branch to go to', async () => {
  setSectionHidden('project', true)
  await open(oldChat)
  expect(commands.find((c) => c.id === 'branch')).toBeUndefined()
})
