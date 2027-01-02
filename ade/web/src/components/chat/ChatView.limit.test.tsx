// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetLimitWaitsForTests,
  seedLimitWaitsForTests,
} from '@/hooks/use-limit-waits'
import type { ChatBackend } from '@/lib/backend'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import type { LimitWait } from '@/lib/limit-waits'
import type { Conversation } from '@/types/chat'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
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
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
// The end of the transcript, and what its cards are told of the limit.
vi.mock('./MessageList', async (importOriginal) => {
  const { useContext } = await import('react')
  const { LastFailureContext } = await import('@/lib/limit-card')
  return {
    ...(await importOriginal<object>()),
    MessageList: ({ header }: { header?: React.ReactNode }) => (
      <div
        data-last-failure={JSON.stringify(useContext(LastFailureContext))}
        data-welcomes={header === undefined || undefined}
      />
    ),
  }
})

import { ChatView } from './ChatView'

const NOW = Date.now()
const HOUR = 3_600_000

const failed: Conversation = {
  id: 'at-its-limit',
  title: 'Fix the parser',
  model: 'anthropic::claude-opus-4-5',
  status: 'error',
  hydrated: true,
  started: true,
  messages: [
    { id: 'm1', role: 'user', content: 'Go', createdAt: NOW - 2_000 },
    {
      id: 'f1',
      role: 'system',
      kind: 'turn-failure',
      content: 'Usage limit reached',
      createdAt: NOW - 1_000,
    },
  ],
  createdAt: 1,
  updatedAt: 2,
}

const waiting: LimitWait = {
  sessionId: failed.id,
  reason: 'limit',
  turnId: 't1',
  state: 'waiting',
  resetsAtMs: NOW + HOUR,
  dueAtMs: NOW + HOUR,
  ownTry: false,
  trying: false,
  lastTriedAtMs: null,
  canCarryOn: true,
}

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetLimitWaitsForTests()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

async function open(limits: boolean, record: LimitWait | null) {
  setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, limits })
  seedLimitWaitsForTests(record ? [record] : [])
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={failed}
          backend={{ id: 'real', stream: vi.fn() } as unknown as ChatBackend}
          modelOptions={[
            { id: 'anthropic::claude-opus-4-5', label: 'Claude Opus 4.5' },
          ]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
}

const line = () => host.querySelector('[data-limit-line]')?.textContent ?? ''
const told = () =>
  JSON.parse(
    host.querySelector<HTMLElement>('[data-last-failure]')?.dataset
      .lastFailure ?? 'null',
  )
const header = () =>
  [...host.querySelectorAll('[role="status"].sr-only')].map(
    (status) => status.textContent,
  )

it('waits at its limit: the line, the header and the failure say so', async () => {
  await open(true, waiting)
  const bars = host.querySelectorAll('[data-limit-line]')
  expect(bars).toHaveLength(1)
  expect(host.querySelector('[data-last-failure]')?.contains(bars[0])).toBe(
    false,
  )
  expect(bars[0].nextElementSibling).toBe(host.querySelector('textarea'))
  // Nor does an empty chat ask what to build while it waits.
  expect(host.querySelector('[data-welcomes]')).toBeNull()
  // At a time today or tomorrow, by when this runs.
  expect(line()).toContain('Carries on')
  expect(line()).toContain('Try now')
  expect(header()).toContain('waiting')
  expect(told()).toEqual({ id: 'f1', stands: 'waits' })
})

it('stays a failure where the chat does not carry on by itself', async () => {
  await open(true, { ...waiting, state: 'off', dueAtMs: null })
  expect(line()).toContain('Back')
  expect(header()).toContain('error')
  expect(told()).toEqual({ id: 'f1', stands: 'holds' })
})

it('waits for its provider: nothing to do but where a sign-in is needed', async () => {
  await open(true, { ...waiting, reason: 'provider_away' })
  expect(line()).toContain('No answer came through')
  expect(header()).toContain('waiting')
  expect(told()).toEqual({ id: 'f1', stands: 'tries' })

  // The try has failed too, and the harness hasn't said yet when the next one is.
  await open(true, { ...waiting, reason: 'provider_away', trying: true })
  expect(line()).toBe('')
  expect(header()).toContain('waiting')

  await open(true, { ...waiting, reason: 'signed_out' })
  expect(line()).toContain('A new sign-in is needed')
  expect(header()).toContain('error')
  expect(told()).toEqual({ id: 'f1', stands: 'holds' })
})

it('changes nothing where the harness keeps no record of limits', async () => {
  await open(false, null)
  expect(line()).toBe('')
  expect(header()).toContain('error')
  expect(told()).toBeNull()
})
