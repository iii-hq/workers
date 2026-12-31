// @vitest-environment jsdom
import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import type { Conversation, Message, ThinkingLevel } from '@/types/chat'

/**
 * Another model picked while messages wait: those that follow the conversation's run on it
 * (`harness::repick_queued`), and each row says what it runs on.
 */

type Composer = {
  model: string
  picksForQueued?: boolean
  onModelChange: (model: string) => Promise<boolean>
  onThinkingLevelChange: (level: ThinkingLevel) => void
  onResume?: () => Promise<void>
}
const mocks = vi.hoisted(() => ({ composer: null as unknown }))
vi.mock('./Composer', () => ({
  Composer: (props: unknown) => {
    mocks.composer = props
    return <textarea />
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: ({ queue }: { queue?: ReactNode }) => queue ?? null,
}))

import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { ChatView } from './ChatView'

const SLOW = 'openai::slow-model'
const QUICK = 'openai::quick-model'
const OPTIONS = [
  { id: SLOW, label: 'Slow' },
  { id: QUICK, label: 'Quick' },
]
const composer = () => mocks.composer as Composer

let root: Root
let host: HTMLDivElement
let said: Message[]
let queue: QueuedMessagePreview[]
/** What the harness was asked for, in order. */
let asked: string[]
let answer: () => void
let ring = () => {}
const repickQueued = vi.fn()
const noop = () => {}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({
    repickQueued: true,
    sendQueued: true,
    resume: true,
  })
  said = []
  asked = []
  queue = [
    row('follows', { follows: true }),
    row('own', {}),
    row('joins', { afterTurn: undefined, joins: true, model: undefined }),
  ]
  // The harness changes its rows, and rings.
  repickQueued.mockReset().mockImplementation(async (_id, { model }) => {
    asked.push(`repick ${model}`)
    await new Promise<void>((resolve) => {
      answer = resolve
    })
    queue = queue.map((each) => (each.follows ? { ...each, model } : each))
    asked.push('repicked')
    ring()
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  host.remove()
  vi.unstubAllGlobals()
})

const row = (
  id: string,
  more: Partial<QueuedMessagePreview>,
): QueuedMessagePreview => ({
  id,
  text: id,
  queuedAt: 1,
  afterTurn: true,
  model: SLOW,
  ...more,
})

const backend = {
  id: 'mock',
  queueMessage: async () => {},
  hasMessage: async () => undefined,
  stream: async function* () {},
  listQueued: async () => queue,
  removeQueued: async () => true,
  resumeQueued: async () => 1,
  resumeState: async () => ({
    how: 'continue',
    turnId: 't',
    untilMs: null,
    passing: false,
  }),
  resumeTurn: async (_id: string, { model }: { model?: string }) => {
    asked.push(`resume on ${model}`)
  },
  sendQueued: async (_id: string, id: string) => {
    asked.push(`send now ${id}`)
    return 'joined'
  },
  onQueuedMessage: (_id: string, listener: () => void) => {
    ring = listener
    return noop
  },
  repickQueued,
} as unknown as ChatBackend

function View({ status }: { status: 'idle' | 'working' }) {
  const [picked, setPicked] = useState<Partial<Conversation>>({ model: SLOW })
  return (
    <TooltipProvider>
      <ChatView
        conversation={
          {
            id: 's-1',
            title: 'Chat',
            started: true,
            hydrated: true,
            status,
            messages: [],
            createdAt: 1,
            updatedAt: 2,
            ...picked,
          } as Conversation
        }
        backend={backend}
        modelOptions={OPTIONS}
        catalogLoading={false}
        onUpdateModel={(_id, model) => setPicked((now) => ({ ...now, model }))}
        onUpdateThinkingLevel={(_id, thinkingLevel) =>
          setPicked((now) => ({ ...now, thinkingLevel }))
        }
        onUpdateWorkingDir={noop}
        onAppendMessage={(_id, message) => said.push(message)}
        onPatchMessage={noop}
        onCompactConversation={noop}
      />
    </TooltipProvider>
  )
}
const settle = () =>
  act(async () => {
    for (let i = 0; i < 20; i += 1) await Promise.resolve()
  })
const show = async (status: 'idle' | 'working') => {
  await act(async () => root.render(<View status={status} />))
  await settle()
}
const pick = async (model: string) => {
  await act(async () => {
    await composer().onModelChange(model)
  })
  await settle()
}
const answered = async () => {
  await act(async () => answer())
  await settle()
}
const models = () =>
  [...host.querySelectorAll('li')].map(
    (item) => item.querySelector('[data-queued-model]')?.textContent ?? null,
  )
const sendNow = () =>
  [...host.querySelectorAll('button')].find((item) =>
    item.textContent?.startsWith('Send now'),
  )

it('a row changes with the pick, one with a model of its own does not', async () => {
  await show('working')
  expect(models()).toEqual(['Runs on Slow', 'Runs on Slow', null])

  await pick(QUICK)
  // At once, before the harness has answered.
  expect(models()).toEqual(['Runs on Quick', 'Runs on Slow', null])
  expect(repickQueued).toHaveBeenCalledExactlyOnceWith('s-1', {
    model: QUICK,
    thinkingLevel: 'default',
    speed: undefined,
  })
  await answered()
  expect(models()).toEqual(['Runs on Quick', 'Runs on Slow', null])
  expect(said).toEqual([])
})

it('a refused change leaves the old name and says why', async () => {
  repickQueued.mockRejectedValue(new Error('not for this agent'))
  await show('working')
  await pick(QUICK)
  expect(models()).toEqual(['Runs on Slow', 'Runs on Slow', null])
  expect(said).toHaveLength(1)
  expect(JSON.stringify(said[0])).toContain('not for this agent')
})

it('the last of several picks counts, one call at a time', async () => {
  await show('working')
  await pick(QUICK)
  await act(async () => composer().onThinkingLevelChange('low'))
  await act(async () => composer().onThinkingLevelChange('high'))
  expect(repickQueued).toHaveBeenCalledOnce()
  expect(models()[0]).toBe('Runs on Quick')
  await answered()
  expect(repickQueued).toHaveBeenCalledTimes(2)
  expect(repickQueued.mock.calls[1][1]).toMatchObject({
    model: QUICK,
    thinkingLevel: 'high',
  })
  expect(models()[0]).toBe('Runs on Quick · High')
  await answered()
})

it('the model can be changed under a running turn only for what waits', async () => {
  await show('working')
  expect(composer().picksForQueued).toBe(true)
  queue = [row('own', {})]
  await act(async () => ring())
  await settle()
  expect(composer().picksForQueued).toBe(false)
  await pick(QUICK)
  expect(composer().model).toBe(SLOW)
  expect(repickQueued).not.toHaveBeenCalled()
})

it('Resume and Send now come after a pick that is on its way', async () => {
  queue = [row('follows', { follows: true, held: true })]
  await show('idle')
  await pick(QUICK)
  // Not awaited: it waits for the pick.
  await act(async () => void composer().onResume?.())
  await settle()
  expect(asked).toEqual([`repick ${QUICK}`])
  await answered()
  expect(asked).toEqual([`repick ${QUICK}`, 'repicked', `resume on ${QUICK}`])

  asked = []
  await pick(SLOW)
  await act(async () => sendNow()?.click())
  await settle()
  expect(asked).toEqual([`repick ${SLOW}`])
  await answered()
  expect(asked).toEqual([`repick ${SLOW}`, 'repicked', 'send now follows'])
})

it('an older harness is asked for nothing, and the row keeps its model', async () => {
  setChatCapabilitiesForTests({ sendQueued: true, resume: true })
  queue = [row('waits', { held: true })]
  await show('idle')
  await pick(QUICK)
  expect(composer().model).toBe(QUICK)
  expect(repickQueued).not.toHaveBeenCalled()
  expect(models()).toEqual(['Runs on Slow'])
})
