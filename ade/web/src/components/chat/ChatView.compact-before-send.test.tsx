// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { setKeepsHistory } from '@/hooks/use-keeps-history'
import type { ChatBackend } from '@/lib/backend'
import type { ContextUsageReport } from '@/lib/backend/types'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  /** The tab's loaded conversations (a sub-agent's parent is looked up here). */
  conversations: [] as unknown[],
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: mocks.conversations,
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    saveDetails: vi.fn(),
    settleUnsentMessage: vi.fn(),
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
/** What the composer was last given. */
let composer: Partial<ComponentProps<typeof ComposerType>> = {}
vi.mock('./Composer', () => ({
  Composer: (props: Partial<ComponentProps<typeof ComposerType>>) => {
    composer = props
    return props.compactBeforeSend ? (
      <CompactBeforeSendChip {...props.compactBeforeSend} />
    ) : null
  },
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
// The transcript reads which kind of locked conversation it is in.
vi.mock('./MessageList', async (importOriginal) => {
  const { useContext } = await import('react')
  const { LockedAccountContext } = await import('@/lib/limit-card')
  return {
    ...(await importOriginal<object>()),
    MessageList: () => (
      <div data-locked={useContext(LockedAccountContext) ?? 'none'} />
    ),
  }
})

import { ChatView } from './ChatView'
import { CompactBeforeSendChip } from './CompactBeforeSendChip'
import type { Composer as ComposerType } from './Composer'

const NOW = Date.now()
const HOUR = 60 * 60_000

const chat: Conversation = {
  id: 'c-back',
  title: 'Fix the parser',
  model: 'anthropic::claude-sonnet-5-5',
  status: 'done',
  hydrated: true,
  started: true,
  messages: [
    { id: 'e_idem_m1', role: 'user', content: 'Go', createdAt: NOW - 3 * HOUR },
  ],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root
let host: HTMLDivElement
const stream = vi.fn()
const queueMessage = vi.fn()
const listQueued = vi.fn()
const removeQueued = vi.fn()
const appended = vi.fn()

function settings(compaction?: unknown) {
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    ...(compaction === undefined ? {} : { compaction }),
  })
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW, toFake: ['Date', 'setTimeout', 'clearTimeout'] })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  setChatCapabilitiesForTests({ autocompact: true, chatSettings: true })
  settings({ idle: 'on_return' })
  composer = {}
  stream.mockReset()
  queueMessage.mockReset().mockResolvedValue(undefined)
  listQueued.mockReset().mockResolvedValue([])
  removeQueued.mockReset().mockResolvedValue(true)
  appended.mockReset()
  for (const id of ['c-back', 'c-other']) setKeepsHistory(id, false)
  // A turn that ends at once.
  stream.mockImplementation(async function* () {})
  mocks.call.mockReset().mockRejectedValue(new Error('no engine in tests'))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  seedChatSettingsForTests(null)
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const report = (
  over: Partial<ContextUsageReport> = {},
): ContextUsageReport => ({
  total: 214_000,
  tokens: 216_000,
  usable: 916_000,
  free: 702_000,
  cacheExpiresAt: NOW - 1,
  takenAt: NOW - 3 * HOUR,
  ...over,
})

async function open(
  context: ContextUsageReport,
  conversation = chat,
  backendId = 'mock',
) {
  const noop = vi.fn()
  const backend = {
    id: backendId,
    stream,
    queueMessage,
    listQueued,
    removeQueued,
    contextUsage: async () => context,
  } as unknown as ChatBackend
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          key={conversation.id}
          conversation={conversation}
          backend={backend}
          modelOptions={[
            { id: 'anthropic::claude-sonnet-5-5', label: 'Claude Sonnet 5.5' },
          ]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={appended}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
}

const chip = () =>
  host.querySelector<HTMLButtonElement>('[data-compact-before-send]')
const click = () => act(async () => chip()?.click())
const send = (text: string) =>
  act(async () => {
    await composer.onSubmit?.({ text, attachments: [] })
  })
/** Whether the last message asked to compact first. */
const compactedFirst = () => stream.mock.calls.at(-1)?.[2].compactFirst === true

it('appears when the cache ends, and Send compacts first', async () => {
  await open(report({ cacheExpiresAt: NOW + HOUR }))
  expect(chip()).toBeNull()
  await act(async () => vi.advanceTimersByTime(HOUR - 1))
  expect(chip()).toBeNull()
  await act(async () => vi.advanceTimersByTime(1))
  expect(chip()?.textContent).toBe('Compact216k')
  expect(chip()?.getAttribute('aria-pressed')).toBe('true')
  await send('And the docs.')
  expect(compactedFirst()).toBe(true)
})

it('leaves a short pause alone, although the cache is gone', async () => {
  const MINUTE = 60_000
  await open(report({ takenAt: NOW - 5 * MINUTE, cacheExpiresAt: NOW - 1 }))
  expect(chip()).toBeNull()
  await send('And the docs.')
  expect(compactedFirst()).toBe(false)
  await act(async () => vi.advanceTimersByTime(54 * MINUTE))
  expect(chip()).toBeNull()
  await act(async () => vi.advanceTimersByTime(MINUTE))
  expect(chip()?.textContent).toBe('Compact216k')
})

it('keeps the whole chat for one message after a click', async () => {
  await open(report())
  await click()
  expect(chip()?.textContent).toBe('Keep216k')
  await send('And the docs.')
  expect(stream).toHaveBeenCalledTimes(1)
  expect(compactedFirst()).toBe(false)
  expect(chip()?.textContent).toBe('Compact216k')
  await send('And the tests.')
  expect(compactedFirst()).toBe(true)
})

it('goes away after a message, until the new cache has ended too', async () => {
  const context = report()
  await open(context)
  await click()
  expect(chip()).not.toBeNull()
  // The answer wrote the whole chat to the provider's cache again.
  stream.mockImplementation(async function* () {
    context.cacheExpiresAt = Date.now() + HOUR
    context.takenAt = Date.now()
    yield { kind: 'assistant-end' }
  })
  await send('And the docs.')
  expect(chip()).toBeNull()
  await act(async () => vi.advanceTimersByTime(HOUR))
  expect(chip()?.textContent).toBe('Compact216k')
})

it('stays at Keep when the message did not go out', async () => {
  await open(report())
  await click()
  // What the backend yields for a send the harness refused.
  stream.mockImplementation(async function* () {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      message: 'harness::send failed — down',
    }
    yield { kind: 'assistant-end' }
  })
  await send('And the docs.')
  expect(chip()?.textContent).toBe('Keep216k')
})

it('stays at Keep after a Stop until the harness took the message', async () => {
  await open(report())
  await click()
  stream.mockImplementation(async function* (_text, _model, options) {
    await new Promise((end) => options.signal.addEventListener('abort', end))
  })
  const stopped = async (text: string) => {
    let sending: unknown
    await act(async () => {
      sending = composer.onSubmit?.({ text, attachments: [] })
    })
    await act(async () => {
      composer.onStop?.()
      await sending
    })
    return stream.mock.calls.at(-1)?.[2]
  }
  const refused = await stopped('And the docs.')
  expect(chip()?.textContent).toBe('Keep216k')
  // The next one goes out before the harness answered the first.
  const taken = await stopped('And the tests.')
  expect(stream).toHaveBeenCalledTimes(2)
  expect(taken.compactFirst).toBeUndefined()
  await act(async () => refused.onSendFailed(new Error('down')))
  expect(chip()?.textContent).toBe('Keep216k')
  await act(async () => taken.onSent())
  expect(chip()?.textContent).toBe('Compact216k')
})

it('is used up by a message that waits behind a running turn', async () => {
  await open(report())
  await click()
  // Another tab started a turn meanwhile.
  await open(report(), { ...chat, status: 'working' })
  await send('And the docs.')
  expect(queueMessage).toHaveBeenCalledTimes(1)
  await open(report(), { ...chat, status: 'done' })
  expect(chip()?.textContent).toBe('Compact216k')
})

it('comes back with a queued message that Stop took back', async () => {
  await open(report())
  await click()
  await open(report(), { ...chat, status: 'working' })
  await send('And the docs.')
  await act(async () => composer.onStop?.())
  expect(removeQueued).toHaveBeenCalledTimes(1)
  await open(report(), { ...chat, status: 'done' })
  expect(chip()?.textContent).toBe('Keep216k')
})

it('stays at Keep while the person looks at another chat', async () => {
  await open(report())
  await click()
  await open(report(), { ...chat, id: 'c-other' })
  expect(chip()?.textContent).toBe('Compact216k')
  await open(report())
  expect(chip()?.textContent).toBe('Keep216k')
})

it("waits behind another agent's compaction, where Stop finds it", async () => {
  setChatCapabilitiesForTests({
    autocompact: true,
    chatSettings: true,
    harnesses: true,
  })
  await open(report(), { ...chat, harness: 'claude-code' }, 'real')
  expect(chip()?.textContent).toBe('Compact216k')
  await send('And the docs.')
  expect(stream).not.toHaveBeenCalled()
  expect(queueMessage.mock.calls[0]?.[2]).toMatchObject({ compactFirst: true })
})

it("keeps the order of a second message behind another agent's compaction", async () => {
  setChatCapabilitiesForTests({
    autocompact: true,
    chatSettings: true,
    harnesses: true,
  })
  await open(report(), { ...chat, harness: 'claude-code' }, 'real')
  // The harness has not answered the first one yet.
  let answer = () => {}
  queueMessage.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        answer = resolve
      }),
  )
  let first: unknown
  await act(async () => {
    first = composer.onSubmit?.({ text: 'And the docs.', attachments: [] })
  })
  await send('And the tests.')
  await act(async () => {
    answer()
    await first
  })
  expect(stream).not.toHaveBeenCalled()
  expect(queueMessage.mock.calls.map(([text]) => text)).toEqual([
    'And the docs.',
    'And the tests.',
  ])
  expect(queueMessage.mock.calls[1]?.[2].compactFirst).toBeUndefined()
})

it("is shown as sent only once the harness doesn't hold it any more", async () => {
  setChatCapabilitiesForTests({
    autocompact: true,
    chatSettings: true,
    harnesses: true,
  })
  const claude: Conversation = { ...chat, harness: 'claude-code' }
  const show = (status: Conversation['status']) =>
    open(report(), { ...claude, status }, 'real')
  const sent = () =>
    appended.mock.calls.filter(([, m]) => m.content === 'And the docs.').length
  queueMessage.mockImplementation(async (_text, _model, options) => {
    listQueued.mockResolvedValue([
      { id: `e_idem_${options.messageId}`, text: 'And the docs.', queuedAt: 1 },
    ])
  })
  await show('done')
  await send('And the docs.')
  expect(queueMessage).toHaveBeenCalledTimes(1)
  expect(sent()).toBe(0)
  // The agent's `/compact` failed, and the harness keeps the message.
  await show('working')
  await show('error')
  expect(sent()).toBe(0)
  // Tried again: the queue drains into a turn.
  await show('working')
  listQueued.mockResolvedValue([])
  await show('done')
  expect(sent()).toBe(1)
})

it.each<[string, () => Promise<void>]>([
  ['below 200k tokens', () => open(report({ tokens: 199_000 }))],
  [
    'without a known cache time',
    () => open(report({ cacheExpiresAt: undefined })),
  ],
  [
    'while the chat works',
    () => open(report(), { ...chat, status: 'working' }),
  ],
  [
    'when the setting is never',
    () => {
      settings({ idle: 'never' })
      return open(report())
    },
  ],
  [
    'on a harness without the setting',
    () => {
      settings()
      return open(report())
    },
  ],
])('is not there %s', async (_, show) => {
  await show()
  expect(chip()).toBeNull()
})
