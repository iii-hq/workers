// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { realBackend } from '@/lib/backend/real'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { insertIntoComposer } from '@/lib/composer-insert'
import { BUILT_IN_HARNESS, setHarnessCatalogForTests } from '@/lib/harnesses'
import type { Attachment, Conversation, Message } from '@/types/chat'

/**
 * The words behind `/fork`, through the composer the chat really mounts: they
 * are in the copy, or here, whatever happens while the copy is being made.
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  call: vi.fn(),
}))
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({
    call: mocks.call,
    on: () => () => {},
    observe: () => () => {},
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'
import { forgetForksForTests } from './fork/fork-runs'

const MODEL = 'openai::gpt-6-astra'
const chat = (id: string): Conversation => ({
  id,
  title: id,
  model: MODEL,
  started: true,
  hydrated: true,
  status: 'idle',
  messages: replies.map((reply, at) => ({
    id: reply,
    role: 'assistant',
    content: 'Done.',
    createdAt: at + 1,
  })),
  createdAt: 1,
  updatedAt: 2,
})

let root: Root
let host: HTMLDivElement
let drafts: Map<string, string>
let replies: string[]
let files: Map<string, Attachment[]>
let said: Message[]
/** The forks asked for, and how each is answered. */
let forks: {
  request: Record<string, unknown>
  copy: (id: string) => void
  refuse: (why: string) => void
}[]

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  sessionStorage.clear()
  forgetForksForTests()
  drafts = new Map()
  replies = ['e1']
  files = new Map()
  said = []
  forks = []
  mocks.call.mockImplementation((id: string, request: object) =>
    id === 'harness::fork'
      ? new Promise((resolve, reject) =>
          forks.push({
            request: request as Record<string, unknown>,
            copy: (copy) => resolve({ session_id: copy }),
            refuse: (message) =>
              reject(
                new Error(JSON.stringify({ code: 'question_waits', message })),
              ),
          }),
        )
      : Promise.resolve(null),
  )
  setChatCapabilitiesForTests({ loaded: true, fork: true })
  setHarnessCatalogForTests({ default: 'iii', harnesses: [BUILT_IN_HARNESS] })
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: (id: string) => drafts.get(id),
    setDraftText: (id: string, text: string) => drafts.set(id, text),
    getDraftAttachments: (id: string) => files.get(id),
    setDraftAttachments: (id: string, list: Attachment[]) =>
      files.set(id, list),
    shellAvailable: false,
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
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 30))
  })
function view(id: string) {
  const noop = vi.fn()
  return (
    <TooltipProvider>
      <ChatView
        key={id}
        conversation={chat(id)}
        backend={realBackend}
        modelOptions={[{ id: MODEL, label: 'Astra' }]}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={(_id, message) => said.push(message)}
        onPatchMessage={noop}
        onCompactConversation={noop}
      />
    </TooltipProvider>
  )
}
async function open(id = 'main') {
  await act(async () => root.render(view(id)))
  await settle()
}
const editor = () =>
  host.querySelector<HTMLElement>('[contenteditable="true"]')?.textContent
async function write(text: string) {
  await act(async () => insertIntoComposer(text))
  await settle()
}
async function send() {
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  await settle()
}
async function fork(words: string) {
  await write(`/fork ${words}`)
  await send()
}
const answer = async (tell: () => void) => {
  await act(async () => tell())
  await settle()
}
/** What a reload leaves: no view, no running call, the tab's own storage. */
async function reload() {
  await act(async () => root.unmount())
  root = createRoot(host)
}

const refused = () => said.map((m) => m.role === 'system' && m.content)

describe('the words behind /fork', () => {
  it('go with the request, and leave the composer to the person', async () => {
    await open()
    await fork('try it')
    expect(forks).toHaveLength(1)
    expect(forks[0].request).toMatchObject({
      session_id: 'main',
      draft: 'try it',
    })
    expect(editor()).toBe('')
    await write('And the plums')
    await answer(() => forks[0].copy('copy'))
    expect(editor()).toBe('And the plums')
    expect(drafts.get('main')).toBe('And the plums')
    // The copy came with them: written here they'd replace what it has now.
    expect(drafts.has('copy')).toBe(false)
    expect(mocks.call.mock.calls.map(([id]) => id)).not.toContain(
      'harness::send',
    )
    expect(sessionStorage).toHaveLength(0)
  })

  it('are back once, beside what was typed, when there is no copy', async () => {
    await open()
    await fork('try it')
    await write('And the plums')
    await answer(() => forks[0].refuse('A question waits.'))
    expect(editor()).toContain('And the plums')
    expect(editor()?.match(/try it/g)).toHaveLength(1)
    expect(refused()).toEqual(['A question waits.'])
    await reload()
    forgetForksForTests()
    await open()
    expect(editor()?.match(/try it/g)).toHaveLength(1)
    expect(forks).toHaveLength(1)
  })

  it('are not shown again on the way back while the copy is made', async () => {
    await open()
    await fork('try it')
    await open('other')
    await open()
    expect(editor()).toBe('')
    await answer(() => forks[0].copy('copy'))
    expect(editor()).toBe('')
    expect(sessionStorage).toHaveLength(0)
  })

  it('come back once when the same was asked for twice', async () => {
    await open()
    await fork('try it')
    await open('other')
    await open()
    await fork('try it')
    expect(forks).toHaveLength(1)
    await answer(() => forks[0].refuse('A question waits.'))
    expect(editor()).toBe('/fork try it')
    expect(refused()).toEqual(['A question waits.'])
  })

  it('stay here while another copy is being made', async () => {
    await open()
    await fork('one')
    await fork('two')
    await vi.waitFor(() =>
      expect(refused()).toEqual([
        'A copy of this chat is being made. Send /fork again when it is there.',
      ]),
    )
    await settle()
    expect(forks).toHaveLength(1)
    expect(editor()).toBe('/fork two')
    // The first one's words are still known, whatever happens to the page.
    await reload()
    forgetForksForTests()
    await open()
    expect(forks[1].request).toEqual(forks[0].request)
    expect(editor()).toBe('/fork two')
  })

  it('outlive a reload: the same fork is asked for again', async () => {
    await open()
    await fork('try it')
    await write('And the plums')
    // The page is gone before the answer, and what it knew with it.
    await reload()
    forgetForksForTests()
    await open()
    expect(forks).toHaveLength(2)
    expect(forks[1].request).toEqual(forks[0].request)
    expect(editor()).toBe('And the plums')
    await answer(() => forks[1].refuse('A question waits.'))
    expect(editor()).toContain('And the plums')
    expect(editor()?.match(/try it/g)).toHaveLength(1)
  })

  it('are only put back in a tab that comes back much later', async () => {
    await open()
    await fork('try it')
    await reload()
    forgetForksForTests()
    const now = Date.now()
    const clock = vi.spyOn(Date, 'now').mockReturnValue(now + 86_400_000)
    await open()
    clock.mockRestore()
    expect(forks).toHaveLength(1)
    expect(editor()).toBe('/fork try it')
  })

  // Prevents: words that nobody sees again while a list can't be read.
  it('are put back when what the engine can never gets known', async () => {
    await open()
    await fork('try it')
    await reload()
    forgetForksForTests()
    setChatCapabilitiesForTests({ loaded: false })
    vi.useFakeTimers()
    try {
      await act(async () => root.render(view('main')))
      await act(async () => vi.advanceTimersByTimeAsync(4_000))
      expect(editor()).toBe('')
      await act(async () => vi.advanceTimersByTimeAsync(2_000))
      expect(editor()).toBe('/fork try it')
      expect(forks).toHaveLength(1)
    } finally {
      vi.useRealTimers()
    }
  })

  it('mean a new copy at a later reply, and the same one at the same', async () => {
    const key = (at: number) => forks[at].request.idempotency_key
    await open()
    await fork('try it')
    await answer(() => forks[0].refuse('The answer got lost.'))
    await send()
    expect(key(1)).toBe(key(0))
    await answer(() => forks[1].refuse('The answer got lost.'))
    replies = ['e1', 'e2']
    await open()
    await send()
    expect(key(2)).not.toBe(key(0))
  })
})
