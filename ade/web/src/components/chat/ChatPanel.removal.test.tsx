// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  remove: vi.fn(),
  getRemovalPreview: vi.fn(),
  watchConversation: vi.fn(() => vi.fn()),
  call: vi.fn(),
  /** The id the mocked sidebar asks to remove. */
  target: 'child2',
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('@/lib/sessions/removal-preview', () => ({
  getRemovalPreview: mocks.getRemovalPreview,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    onRemove,
    onArchived,
  }: {
    onRemove: (id: string) => void
    onArchived: (id: string, archived: boolean) => void
  }) => (
    <>
      <button type="button" onClick={() => onRemove(mocks.target)}>
        Request removal
      </button>
      <button type="button" onClick={() => onArchived(mocks.target, true)}>
        Archive
      </button>
      <button type="button" onClick={() => onArchived(mocks.target, false)}>
        Undo
      </button>
    </>
  ),
}))
vi.mock('./ChatView', () => ({ ChatView: () => <div>Chat</div> }))

import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { DeletionFailedError } from '@/lib/sessions/delete-tree'
import { ChatPanel } from './ChatPanel'

function conversation(id: string, parentId?: string): Conversation {
  return {
    id,
    title: id === 'child2' ? 'Selected child' : id,
    parentId,
    status: 'done',
    model: null,
    messages: [],
    hydrated: true,
    createdAt: 1,
    updatedAt: 1,
  }
}
const parent = conversation('parent')
const child = conversation('child2', 'parent')
let root: Root
let host: HTMLDivElement

function deferred() {
  let resolve!: () => void
  let reject!: (error: Error) => void
  const promise = new Promise<void>((done, fail) => {
    resolve = done
    reject = fail
  })
  return { promise, resolve, reject }
}

function button(text: string) {
  const match = [...document.querySelectorAll('button')].find(
    (node) => node.textContent === text,
  )
  if (!match) throw new Error(`Missing button: ${text}`)
  return match
}
const dialog = () => document.querySelector('[role="alertdialog"]')
const click = async (text: string) => act(async () => button(text).click())
const pressEscape = async () =>
  act(async () => {
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
    )
  })
const clickOutside = async () => {
  // Radix installs the outside-pointer listener on the next task, so the
  // same pointer gesture that opened the dialog cannot also dismiss it.
  await new Promise((resolve) => setTimeout(resolve, 0))
  await act(async () => {
    document.body.dispatchEvent(
      new MouseEvent('pointerdown', { bubbles: true }),
    )
    document.body.dispatchEvent(new MouseEvent('pointerup', { bubbles: true }))
    document.body.click()
  })
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  mocks.target = 'child2'
  mocks.remove.mockResolvedValue(undefined)
  mocks.getRemovalPreview.mockReset().mockResolvedValue({
    id: 'child2',
    title: 'Selected child',
    parentId: 'parent',
    hasChildren: true,
    hasRunningWork: true,
    empty: false,
  })
  mocks.useConversationsCtx.mockReturnValue({
    conversations: [
      parent,
      conversation('child1', 'parent'),
      child,
      conversation('grandchild1', 'child2'),
    ],
    activeId: parent.id,
    active: parent,
    watchConversation: mocks.watchConversation,
    remove: mocks.remove,
    createNew: vi.fn(),
    select: vi.fn(),
    rename: vi.fn(),
    backend: {},
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set<string>(),
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel />
      </TooltipProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

describe('servers a chat leaves behind', () => {
  const server = (port: number, session_id: string, extra = {}) => ({
    id: `s-${port}`,
    port,
    host: '127.0.0.1',
    url: `http://localhost:${port}`,
    name: 'vite',
    session_id,
    can_stop: true,
    ...extra,
  })
  let servers: ReturnType<typeof server>[]
  let refuse: boolean
  /** As the worker: one it doesn't know by that id is `gone`. */
  const stop = (id: string) => {
    if (refuse) return Promise.reject(new Error('it did not end'))
    const state = servers.some((it) => it.id === id) ? 'stopped' : 'gone'
    servers = servers.filter((it) => it.id !== id)
    return Promise.resolve({ state })
  }
  const stopped = () =>
    mocks.call.mock.calls
      .filter(([fn]) => fn === 'shell::servers::stop')
      .map(([, payload]) => payload)

  const kept = () => mocks.remove.mock.lastCall?.[1]?.keepJobs
  /** The question says of the commands what the deletion does. */
  const saysTheyEnd = () =>
    dialog()?.textContent?.includes('in the background will end too')

  beforeEach(async () => {
    refuse = false
    // Its own, its sub-agent's, and another chat's.
    servers = [server(5173, 'child2'), server(6000, 'child1')]
    mocks.call.mockImplementation((fn: string, { id }: { id: string }) => {
      if (fn === 'shell::servers::list')
        return Promise.resolve({ servers, supported: true, read_at_ms: 1 })
      if (fn === 'shell::servers::stop') return stop(id)
      return Promise.reject(new Error(fn))
    })
    await act(async () => setChatCapabilitiesForTests({ servers: true }))
  })

  it('says so when a chat is archived, and stops them there', async () => {
    servers.push(server(5174, 'grandchild1'))
    await click('Archive')
    const text = () => host.textContent ?? ''
    expect(text()).toContain('2 servers still run')
    expect(text()).toContain(
      'vite on 5173, vite on 5174, from “Selected child”',
    )
    expect(text()).not.toContain('6000')
    expect(stopped()).toEqual([])
    await click('Stop')
    expect(stopped()).toEqual([{ id: 's-5173' }, { id: 's-5174' }])
    expect(text()).not.toContain('still run')
  })

  it('says nothing any more once the chat is out of the archive again', async () => {
    await click('Archive')
    expect(host.textContent).toContain('1 server still runs')
    await click('Undo')
    expect(host.textContent).not.toContain('still run')
    // Also when the servers are known only after the undo.
    let answer = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ servers, supported: true, read_at_ms: 1 })
        }),
    )
    await click('Archive')
    await click('Undo')
    await act(async () => answer())
    expect(host.textContent).not.toContain('still run')
  })

  it('says nothing about a chat without servers', async () => {
    servers = [server(6000, 'child1')]
    await click('Archive')
    expect(host.textContent).not.toContain('still run')
  })

  it('stops them with the chat, unless the tick is taken away', async () => {
    await click('Request removal')
    expect(dialog()?.textContent).toContain('1 server still runs: vite on 5173')
    const tick = () => dialog()?.querySelector('input')
    expect(tick()?.checked).toBe(true)
    expect(saysTheyEnd()).toBe(true)
    await click('Stop and delete')
    expect(mocks.remove).toHaveBeenCalledOnce()
    expect(kept()).toBe(false)
    expect(stopped()).toEqual([{ id: 's-5173' }])

    mocks.call.mockClear()
    servers = [server(5173, 'child2')]
    await click('Request removal')
    await act(async () => tick()?.click())
    expect(saysTheyEnd()).toBe(false)
    await click('Stop and delete')
    expect(mocks.remove).toHaveBeenCalledTimes(2)
    expect(kept()).toBe(true)
    expect(stopped()).toEqual([])
  })

  it('takes no other choice once their stop went with a deletion', async () => {
    mocks.remove.mockRejectedValue(new DeletionFailedError('no'))
    await click('Request removal')
    const tick = () => dialog()?.querySelector('input')
    await act(async () => tick()?.click())
    await click('Stop and delete')
    expect(kept()).toBe(true)
    // It left them running, so the person may still change their mind.
    expect(tick()?.disabled).toBe(false)
    await act(async () => tick()?.click())
    await click('Retry stop and delete')
    expect(kept()).toBe(false)
    // The harness may have ended them by now, or do it any moment.
    expect(tick()?.disabled).toBe(true)
    await click('Close')
    await click('Request removal')
    expect(tick()?.disabled).toBe(true)
    expect(tick()?.checked).toBe(true)
  })

  it('says what the first deletion does while nobody knows how it ended', async () => {
    mocks.remove.mockRejectedValue(new Error('Timed out'))
    await click('Request removal')
    const tick = () => dialog()?.querySelector('input')
    await act(async () => tick()?.click())
    await click('Stop and delete')
    expect(kept()).toBe(true)
    // The harness still works on the first one, and takes no other choice.
    await act(async () => tick()?.click())
    expect(saysTheyEnd()).toBe(false)
    await click('Close')
    await click('Request removal')
    expect(saysTheyEnd()).toBe(false)
    mocks.remove.mockRejectedValue(new DeletionFailedError('no'))
    await click('Stop and delete')
    expect(kept()).toBe(true)
    // That one is over: the next is a new one.
    expect(saysTheyEnd()).toBe(true)
    await click('Retry stop and delete')
    expect(kept()).toBe(false)
  })

  const ownEnd = 'What Claude Code itself still runs will end too.'
  it.each([
    ['of a chat that goes too', ['grandchild1'], true],
    ['of none, where all run on iii', [], false],
    // Its view alone goes: the session is the parent chat's.
    ['of none, below a chat of that harness', ['parent', 'child2'], false],
  ])("says that a harness's own commands end: %s", async (_, on, says) => {
    const capabilities = { ...ALL_HARNESS_CAPABILITIES, background: true }
    const iii = { ...BUILT_IN_HARNESS, capabilities }
    const claude = { ...iii, id: 'claude-code', name: 'Claude Code' }
    const { conversations, ...rest } = mocks.useConversationsCtx()
    mocks.useConversationsCtx.mockReturnValue({
      ...rest,
      conversations: conversations.map((chat: Conversation) =>
        on.includes(chat.id) ? { ...chat, harness: 'claude-code' } : chat,
      ),
    })
    // The question stands before the list has answered.
    let answer = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ servers, supported: true, read_at_ms: 1 })
        }),
    )
    await act(async () => {
      setHarnessCatalogForTests({ default: 'iii', harnesses: [iii, claude] })
      setChatCapabilitiesForTests({ servers: true, harnesses: true })
    })
    try {
      const ends = () => dialog()?.textContent?.includes('itself still runs')
      await click('Request removal')
      expect(ends()).toBe(says)
      await act(async () => answer())
      // The one sentence for all commands says it now.
      expect(saysTheyEnd()).toBe(true)
      expect(ends()).toBe(false)
      await act(async () => dialog()?.querySelector('input')?.click())
      expect(saysTheyEnd()).toBe(false)
      expect(dialog()?.textContent?.includes(ownEnd)).toBe(says)
    } finally {
      setHarnessCatalogForTests(null)
    }
  })

  it('keeps the tick away when the list is gone at the click', async () => {
    await click('Request removal')
    await act(async () => dialog()?.querySelector('input')?.click())
    await act(async () => setChatCapabilitiesForTests({}))
    await click('Stop and delete')
    expect(kept()).toBe(true)
  })

  it('stops only what it may when another needs its own question', async () => {
    servers = [
      server(5173, 'child2'),
      server(5174, 'child2', { ask_first: true }),
    ]
    const deletion = deferred()
    mocks.remove.mockReturnValueOnce(deletion.promise)
    await click('Request removal')
    const tick = () => dialog()?.querySelector('input')
    expect(tick()?.disabled).toBe(false)
    await click('Stop and delete')
    expect(kept()).toBe(true)
    // What was agreed to is done, so nothing can be changed meanwhile.
    expect(tick()?.disabled).toBe(true)
    await act(async () => deletion.resolve())
    expect(stopped()).toEqual([{ id: 's-5173' }])
  })

  it('leaves the background jobs of a chat without servers to their end', async () => {
    servers = [server(6000, 'child1')]
    await click('Request removal')
    await click('Stop and delete')
    expect(kept()).toBe(false)
  })

  it("names a side chat's servers, which goes with its chat", async () => {
    const side = {
      ...conversation('side', 'parent'),
      sessionMetadata: { side_chat_of: 'grandchild1' },
    }
    mocks.useConversationsCtx.mockReturnValue({
      ...mocks.useConversationsCtx(),
      conversations: [
        side,
        ...mocks.useConversationsCtx().conversations,
        conversation('helper', 'side'),
      ],
    })
    servers = [server(5173, 'side'), server(5174, 'helper')]
    await click('Request removal')
    expect(dialog()?.textContent).toContain('2 servers still run')
  })

  describe('of chats that are not in the list of this page', () => {
    /** What `session::get` answers for each. */
    let stored: Record<string, Record<string, unknown> | Error>
    beforeEach(() => {
      stored = {
        // A sub-agent of a side chat of the selected one's sub-agent.
        far: { parent_session_id: 'side' },
        side: { side_chat_of: 'grandchild1', parent_session_id: 'child1' },
        stranger: { parent_session_id: 'child1' },
        gone: Object.assign(new Error('session/not_found: gone'), {
          code: 'session/not_found',
        }),
      }
      const others = mocks.call.getMockImplementation()
      mocks.call.mockImplementation((fn: string, payload) => {
        if (fn !== 'session::get') return others?.(fn, payload)
        const metadata = stored[payload.session_id]
        return metadata instanceof Error
          ? Promise.reject(metadata)
          : Promise.resolve({ meta: { metadata } })
      })
    })

    it('names their servers all the same, and no others', async () => {
      servers = [
        server(5173, 'far'),
        server(5174, 'stranger'),
        server(5175, 'gone'),
      ]
      await click('Request removal')
      expect(dialog()?.textContent).toContain('1 server still runs')
      expect(dialog()?.textContent).toContain('vite on 5173')
      await act(async () => dialog()?.querySelector('input')?.click())
      await click('Stop and delete')
      expect(kept()).toBe(true)
      expect(stopped()).toEqual([])
    })

    it('ends nothing when one of them could not be read', async () => {
      stored.far = new Error('Invocation timeout')
      servers = [server(5173, 'far')]
      await click('Request removal')
      expect(dialog()?.textContent).toContain('could not be checked')
      await click('Stop and delete')
      expect(kept()).toBe(true)
    })
  })

  it('takes no answer that was meant for an earlier opening', async () => {
    let first = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          first = () => resolve({ servers: [], supported: true, read_at_ms: 1 })
        }),
    )
    await click('Request removal')
    await click('Cancel')
    await click('Request removal')
    await act(async () => dialog()?.querySelector('input')?.click())
    await act(async () => first())
    expect(dialog()?.textContent).toContain('1 server still runs')
    await click('Stop and delete')
    expect(kept()).toBe(true)
    expect(stopped()).toEqual([])
  })

  it('says so when they were read only after the chat was deleted', async () => {
    let answer = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ servers, supported: true, read_at_ms: 1 })
        }),
    )
    await click('Request removal')
    expect(dialog()?.textContent).not.toContain('still run')
    expect(saysTheyEnd()).toBe(false)
    await click('Stop and delete')
    await act(async () => answer())
    // Nobody was asked, so nothing is stopped.
    expect(kept()).toBe(true)
    expect(stopped()).toEqual([])
    expect(host.textContent).toContain('1 server still runs')
    expect(host.textContent).toContain('which was deleted')
    await click('Stop')
    expect(stopped()).toEqual([{ id: 's-5173' }])
  })

  const fails = () => Promise.reject(new Error('Invocation timeout'))
  it.each([
    ['fails', fails, 'Invocation timeout'],
    ['answers nothing', () => Promise.resolve(null), 'gave no list'],
  ])(
    'says that they could not be checked when the list %s',
    async (_, list, why) => {
      const said = 'Running servers could not be checked'
      mocks.call.mockImplementationOnce(list)
      await click('Archive')
      expect(host.textContent).toContain(said)
      expect(host.textContent).toContain('“Selected child”')
      expect(host.textContent).toContain(why)
      await click('Dismiss')
      expect(host.textContent).not.toContain(said)

      mocks.call.mockImplementationOnce(list)
      await click('Request removal')
      expect(dialog()?.textContent).toContain(said)
      expect(dialog()?.textContent).toContain(why)
      expect(dialog()?.querySelector('input')).toBeNull()
      await click('Stop and delete')
      // The chat goes all the same, and the question has said it already.
      expect(mocks.remove).toHaveBeenCalledOnce()
      expect(kept()).toBe(true)
      expect(stopped()).toEqual([])
      expect(host.textContent).not.toContain(said)
    },
  )

  it('says it afterwards when it fails only once the delete is confirmed', async () => {
    let fail = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          fail = () => reject(new Error('Invocation timeout'))
        }),
    )
    await click('Request removal')
    await click('Stop and delete')
    await act(async () => fail())
    expect(host.textContent).toContain('Running servers could not be checked')
    expect(host.textContent).toContain('after it was deleted')
  })

  it.each([
    ['is not installed', async () => setChatCapabilitiesForTests({})],
    [
      'has left meanwhile',
      async () => {
        mocks.call.mockRejectedValue({
          code: 'function_not_found',
          message: 'Function shell::servers::list not found',
        })
      },
    ],
    [
      "can't read ports there",
      async () => {
        mocks.call.mockResolvedValue({
          servers: [],
          supported: false,
          read_at_ms: 1,
        })
      },
    ],
  ])('says nothing where the IDE worker %s', async (_, prepare) => {
    await act(prepare)
    await click('Archive')
    await click('Request removal')
    expect(dialog()?.textContent).not.toContain('servers')
    await click('Stop and delete')
    expect(mocks.remove).toHaveBeenCalledOnce()
    expect(host.textContent).not.toContain('servers')
  })

  it('stops nothing it asked about only while the chat was deleted', async () => {
    let answer = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ servers, supported: true, read_at_ms: 1 })
        }),
    )
    const deletion = deferred()
    mocks.remove.mockReturnValueOnce(deletion.promise)
    await click('Request removal')
    await click('Stop and delete')
    await act(async () => answer())
    // No tick for something that isn't going to happen.
    expect(dialog()?.textContent).not.toContain('still run')
    expect(dialog()?.querySelector('input')).toBeNull()
    await act(async () => deletion.resolve())
    expect(stopped()).toEqual([])
    expect(host.textContent).toContain('1 server still runs')
    expect(host.textContent).toContain('which was deleted')
  })

  it('asks about them after all when the chat was not deleted', async () => {
    let answer = () => {}
    mocks.call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ servers, supported: true, read_at_ms: 1 })
        }),
    )
    const deletion = deferred()
    mocks.remove.mockReturnValueOnce(deletion.promise)
    await click('Request removal')
    await click('Stop and delete')
    await act(async () => answer())
    await act(async () => deletion.reject(new Error('no')))
    expect(dialog()?.textContent).toContain('1 server still runs: vite on 5173')
    expect(dialog()?.querySelector('input')?.checked).toBe(true)
    expect(stopped()).toEqual([])
  })

  it('names what a stop ends besides the servers of the chat', async () => {
    servers = [server(5173, 'child2', { also_ends: [6000] })]
    await click('Request removal')
    expect(dialog()?.textContent).toContain(
      'vite on 5173 (a stop ends 6000 too)',
    )
  })

  it('stops one that started again since, under its new id', async () => {
    await click('Archive')
    servers = [{ ...server(5173, 'child2'), id: 's-new' }]
    await click('Stop')
    expect(stopped()).toEqual([{ id: 's-new' }])
    expect(host.textContent).not.toContain('still run')
  })

  it('says so when one starts again as it is stopped', async () => {
    await click('Archive')
    mocks.call.mockImplementationOnce((fn: string) => {
      expect(fn).toBe('shell::servers::list')
      const answer = { servers, supported: true, read_at_ms: 1 }
      // Its program restarts itself between the list and the stop.
      servers = [{ ...server(5173, 'child2'), id: 's-new' }]
      return Promise.resolve(answer)
    })
    await click('Stop')
    expect(stopped()).toEqual([{ id: 's-5173' }])
    const alert = host.querySelector('[role="alert"]')
    expect(alert?.textContent).toContain('1 server still runs')
    expect(alert?.textContent).toContain('vite on 5173 started again.')
  })

  it('keeps a notice for each chat', async () => {
    await click('Archive')
    mocks.target = 'child1'
    await click('Archive')
    expect(host.textContent).toContain('from “Selected child”')
    expect(host.textContent).toContain('vite on 6000')
    const stopFirst = [...host.querySelectorAll('button')].find(
      (el) => el.textContent === 'Stop',
    )
    await act(async () => stopFirst?.click())
    expect(stopped()).toEqual([{ id: 's-5173' }])
    expect(host.textContent).not.toContain('from “Selected child”')
    expect(host.textContent).toContain('vite on 6000')
  })

  it('leaves them alone when the chat could not be deleted', async () => {
    mocks.remove.mockRejectedValueOnce(new Error('no'))
    await click('Request removal')
    await click('Stop and delete')
    expect(stopped()).toEqual([])
  })

  it('keeps one in sight that could not be stopped', async () => {
    refuse = true
    await click('Request removal')
    await click('Stop and delete')
    const alert = host.querySelector('[role="alert"]')
    expect(alert?.textContent).toContain('1 server still runs')
    expect(alert?.textContent).toContain('it did not end')
  })

  it('offers no tick for one that needs a question of its own', async () => {
    servers = [server(5173, 'child2', { ask_first: true })]
    await click('Request removal')
    expect(dialog()?.textContent).toContain('1 server still runs')
    expect(dialog()?.querySelector('input')).toBeNull()
    expect(saysTheyEnd()).toBe(false)
    await click('Stop and delete')
    expect(kept()).toBe(true)
    expect(stopped()).toEqual([])
  })
})

describe('ChatPanel contextual delete confirmation', () => {
  it.each([
    [false, false, 'Delete'],
    [true, false, 'Delete'],
    [false, true, 'Stop and delete'],
    [true, true, 'Stop and delete'],
  ] as const)(
    'children=%s, running=%s labels the action %s',
    async (hasChildren, hasRunningWork, label) => {
      mocks.getRemovalPreview.mockResolvedValueOnce({
        id: 'child2',
        title: 'Selected child',
        hasChildren,
        hasRunningWork,
        empty: false,
      })
      await click('Request removal')
      expect(button(label).disabled).toBe(false)
      expect(dialog()?.querySelector('h2')?.textContent).toBe(`${label} chat?`)
      expect(dialog()?.textContent?.includes('subagent')).toBe(hasChildren)
      expect(dialog()?.textContent?.includes('Running work')).toBe(
        hasRunningWork,
      )
      expect(dialog()?.textContent).not.toContain('parent')
      expect(mocks.remove).not.toHaveBeenCalled()
    },
  )

  it('removes a verified empty leaf without opening a confirmation', async () => {
    mocks.getRemovalPreview.mockResolvedValueOnce({
      id: 'child2',
      title: 'Empty chat',
      hasChildren: false,
      hasRunningWork: false,
      empty: true,
    })
    const pending = deferred()
    mocks.remove.mockReturnValueOnce(pending.promise)
    await click('Request removal')
    await click('Request removal')
    expect(dialog()).toBeNull()
    expect(mocks.remove).toHaveBeenCalledTimes(1)
    expect(document.querySelector('[role="status"]')?.textContent).toBe(
      'Deleting…',
    )
    await act(async () => pending.resolve())
    expect(dialog()).toBeNull()
  })

  it('surfaces failure of direct empty deletion with a Delete retry', async () => {
    mocks.getRemovalPreview.mockResolvedValueOnce({
      id: 'child2',
      title: 'Empty chat',
      hasChildren: false,
      hasRunningWork: false,
      empty: true,
    })
    mocks.remove.mockRejectedValueOnce(new Error('disconnected'))
    await click('Request removal')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'disconnected',
    )
    expect(dialog()?.textContent).not.toContain('subagent')
    await click('Retry delete')
    expect(mocks.remove).toHaveBeenCalledTimes(2)
    expect(dialog()).toBeNull()
  })

  it('does not assume empty when the preview fails, and retries the read', async () => {
    mocks.getRemovalPreview.mockRejectedValueOnce(new Error('offline'))
    await click('Request removal')
    expect(dialog()).toBeNull()
    expect(mocks.remove).not.toHaveBeenCalled()
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'offline',
    )
    await click('Try again')
    expect(dialog()).not.toBeNull()
    expect(mocks.getRemovalPreview).toHaveBeenCalledTimes(2)
    expect(mocks.remove).not.toHaveBeenCalled()
  })
  it('clears a failed preview once session::on-deleted removes that conversation', async () => {
    mocks.getRemovalPreview.mockRejectedValueOnce(new Error('offline'))
    await click('Request removal')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'offline',
    )
    mocks.useConversationsCtx.mockReturnValue({
      ...mocks.useConversationsCtx(),
      conversations: [parent],
    })
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ChatPanel />
        </TooltipProvider>,
      ),
    )
    await click('Try again')
    expect(document.querySelector('[role="alert"]')).toBeNull()
    expect(mocks.getRemovalPreview).toHaveBeenCalledTimes(1)
    expect(mocks.remove).not.toHaveBeenCalled()
  })

  it('keeps a failed preview for another conversation when a missing id is requested', async () => {
    mocks.getRemovalPreview.mockRejectedValueOnce(new Error('offline'))
    await click('Request removal')
    mocks.target = 'already-deleted'
    await click('Request removal')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'offline',
    )
    await click('Try again')
    expect(mocks.getRemovalPreview).toHaveBeenCalledTimes(2)
    expect(mocks.getRemovalPreview.mock.calls[1][0].id).toBe('child2')
  })

  it('ignores a preview completed after the panel unmounts', async () => {
    let resolve!: (value: unknown) => void
    mocks.getRemovalPreview.mockReturnValueOnce(
      new Promise((done) => {
        resolve = done
      }),
    )
    await click('Request removal')
    await act(async () => root.render(null))
    await act(async () =>
      resolve({
        id: 'child2',
        title: 'Empty chat',
        hasChildren: false,
        hasRunningWork: false,
        empty: true,
      }),
    )
    expect(mocks.remove).not.toHaveBeenCalled()
  })

  it('uses Deleting progress for an inactive conversation', async () => {
    mocks.getRemovalPreview.mockResolvedValueOnce({
      id: 'child2',
      title: 'Selected child',
      hasChildren: false,
      hasRunningWork: false,
      empty: false,
    })
    const pending = deferred()
    mocks.remove.mockReturnValueOnce(pending.promise)
    await click('Request removal')
    await click('Delete')
    expect(button('Deleting…').disabled).toBe(true)
    expect(dialog()?.textContent).not.toContain('Stopping')
    await act(async () => pending.resolve())
  })

  it('only opens confirmation, describes descendants and surviving parent, and focuses Cancel', async () => {
    await click('Request removal')
    // The description says what happens, not which conversation: the
    // title is the row the user just picked.
    expect(dialog()?.textContent).not.toContain('Selected child')
    expect(dialog()?.textContent).toContain(
      'This chat and its subagent chats will be permanently deleted.',
    )
    expect(dialog()?.textContent).toContain(
      'Any commands still running in the background will end too. The parent will be notified, not stopped or deleted. This cannot be undone.',
    )
    // The dialog hands focus to Cancel on its next frame.
    await act(() => new Promise<void>((r) => requestAnimationFrame(() => r())))
    expect(document.activeElement).toBe(button('Cancel'))
    expect(mocks.remove).not.toHaveBeenCalled()
  })

  it.each(['cancel', 'escape', 'outside'] as const)(
    '%s before acceptance makes no call',
    async (action) => {
      await click('Request removal')
      if (action === 'cancel') await click('Cancel')
      else if (action === 'escape') await pressEscape()
      else await clickOutside()
      expect(dialog()).toBeNull()
      expect(mocks.remove).not.toHaveBeenCalled()
    },
  )

  it('sends the selected id once, prevents double confirmation and pending dismiss, and waits for completion', async () => {
    const pending = deferred()
    mocks.remove.mockReturnValueOnce(pending.promise)
    await click('Request removal')
    await act(async () => {
      const confirm = button('Stop and delete')
      confirm.click()
      confirm.click()
    })
    expect(mocks.remove).toHaveBeenCalledTimes(1)
    expect(mocks.remove).toHaveBeenCalledWith('child2', {
      signal: expect.any(AbortSignal),
      keepJobs: false,
    })
    expect(button('Stopping and deleting…').disabled).toBe(true)
    expect(button('Cancel').disabled).toBe(true)
    await pressEscape()
    await clickOutside()
    await act(async () => {
      dialog()
        ?.querySelector<HTMLButtonElement>('[aria-label="Close"]')
        ?.click()
    })
    expect(dialog()).not.toBeNull()
    expect(dialog()?.getAttribute('aria-busy')).toBe('true')
    await act(async () => pending.resolve())
    expect(dialog()).toBeNull()
  })

  it('keeps the title if session::on-deleted removes the sidebar row during the wait', async () => {
    const pending = deferred()
    mocks.remove.mockReturnValueOnce(pending.promise)
    await click('Request removal')
    await click('Stop and delete')
    mocks.useConversationsCtx.mockReturnValue({
      ...mocks.useConversationsCtx(),
      conversations: [parent],
    })
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ChatPanel />
        </TooltipProvider>,
      ),
    )
    expect(dialog()?.textContent).toContain('This chat')
    await act(async () => pending.reject(new Error('finalization failed')))
    expect(dialog()?.textContent).toContain('This chat')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'finalization failed',
    )
    await click('Retry stop and delete')
    expect(mocks.remove).toHaveBeenCalledTimes(2)
    expect(mocks.remove.mock.calls[1][0]).toBe('child2')
    expect(dialog()).toBeNull()
  })

  it('keeps long titles and full errors accessible in the compact dialog', async () => {
    const title = 'Very long conversation '.repeat(30)
    const error = 'Remote invocation failed: '.repeat(100)
    mocks.getRemovalPreview.mockResolvedValueOnce({
      id: 'child2',
      title,
      hasChildren: false,
      hasRunningWork: false,
      empty: false,
    })
    mocks.remove.mockRejectedValueOnce(new Error(error))
    await click('Request removal')
    const descriptionId = dialog()?.getAttribute('aria-describedby')
    const description = document.getElementById(descriptionId ?? '')
    expect(description?.textContent).not.toContain(title)
    expect(description?.textContent).toBe(
      'This chat will be permanently deleted. Any commands still running in the background will end too. This cannot be undone.',
    )
    await click('Delete')
    const alert = dialog()?.querySelector('[role="alert"]')
    expect(alert).not.toBeNull()
    expect(alert?.textContent).toContain(error)
    expect(button('Close').disabled).toBe(false)
    expect(button('Retry delete').disabled).toBe(false)
  })

  it('preserves the conversation and error after failure, with safe retry', async () => {
    mocks.remove.mockRejectedValueOnce(new Error('function_not_found'))
    await click('Request removal')
    await click('Stop and delete')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'function_not_found',
    )
    expect(mocks.useConversationsCtx().conversations).toContain(child)
    expect(dialog()?.textContent).toContain('This chat')
    expect(button('Retry stop and delete').disabled).toBe(false)
    await click('Retry stop and delete')
    expect(mocks.remove).toHaveBeenCalledTimes(2)
    expect(dialog()).toBeNull()
  })

  it('unmount stops the client wait, not the backend operation', async () => {
    const pending = deferred()
    mocks.remove.mockReturnValueOnce(pending.promise)
    await click('Request removal')
    await click('Stop and delete')
    const signal = mocks.remove.mock.calls[0][1].signal as AbortSignal
    await act(async () => root.render(null))
    expect(signal.aborted).toBe(true)
    await act(async () => pending.resolve())
    expect(mocks.remove).toHaveBeenCalledTimes(1)
  })
})
