// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { type AskEntry, parseAskEntry } from '@/lib/backend/ask-entries'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { NeedsYouBar } from './NeedsYouBar'
import { ARM_DELAY_MS } from './use-armed'
import { NeedsYouContext, useNeedsYou } from './use-needs-you'

/** The bar that answers what an agent asks leave for. */

const call = (n: number): FunctionCallMessage => ({
  id: `m${n}`,
  role: 'function-call',
  functionId: `notes::f${n}`,
  input: {},
  functionCallId: `fc-${n}`,
  sessionId: 's',
  pendingApproval: true,
  pendingAt: n,
  createdAt: n,
})
const card = (over: object = {}) =>
  parseAskEntry({
    session_id: 's',
    question_id: 'q',
    state: 'open',
    asked_at: 1,
    about: { class: 'security' },
    questions: [
      {
        header: 'Permission',
        question: 'May Claude Code run npm test?',
        options: [{ label: 'Yes, this time' }, { label: 'No' }],
      },
    ],
    permission: {
      kind: 'shell',
      plain: 'run npm test',
      choices: [
        { label: 'Yes, this time', kind: 'allow_once' },
        { label: 'No', kind: 'deny' },
      ],
    },
    ...over,
  }) as AskEntry

const resolve = vi.fn(async () => {})
const always = vi.fn(async () => {})
const answerAsk = vi.fn(
  async (): Promise<AskEntry | null> => ({ ...card(), state: 'answered' }),
)
const sendMessage = vi.fn()
const announce = vi.fn()
const insert = vi.fn()
let entries: AskEntry[] = []
let changed = () => {}
let writing = false

const backend = {
  askEntries: async () => entries,
  answerAsk,
  onAskChanged: (_: string, run: () => void) => {
    changed = run
    return () => {}
  },
}
const calls = { resolve, always }
const composer = { isWriting: () => writing, focus: () => {}, insert }

function Chat({ messages }: { messages: readonly Message[] }) {
  const needsYou = useNeedsYou({
    backend,
    sessionId: 's',
    messages,
    waitingOnAnswer: false,
    calls,
    sendMessage,
    announce,
    subagentOf: () => null,
  })
  return (
    <TooltipProvider>
      <NeedsYouContext.Provider value={needsYou}>
        <NeedsYouBar harness="Claude Code" composer={composer} />
      </NeedsYouContext.Provider>
    </TooltipProvider>
  )
}

let host: HTMLDivElement
let root: Root
const show = (...messages: Message[]) =>
  act(async () => root.render(<Chat messages={messages} />))
const wait = (ms = ARM_DELAY_MS) =>
  act(async () => {
    vi.advanceTimersByTime(ms)
  })
const action = (name: string) => {
  const button = document.querySelector<HTMLButtonElement>(
    `[data-message-action="${name}"]`,
  )
  if (!button) throw new Error(`no ${name}`)
  return button
}
/** A finger: it goes down, then the click comes. */
const down = (button: HTMLElement) =>
  act(async () => {
    button.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  })
const up = (button: HTMLElement) =>
  act(async () => {
    button.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 }),
    )
  })
const tap = async (button: HTMLElement) => {
  await down(button)
  await up(button)
}
const write = async (text: string) => {
  if (!host.querySelector('textarea'))
    await tap(host.querySelector('[data-deny-instead]') as HTMLElement)
  const field = host.querySelector('textarea') as HTMLTextAreaElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  vi.clearAllMocks()
  entries = []
  writing = false
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a press that was not meant for this request', () => {
  it('does not count while the request is new', async () => {
    await show(call(1))
    await tap(action('approve'))
    await tap(action('deny'))
    expect(resolve).not.toHaveBeenCalled()
    await wait()
    await tap(action('approve'))
    expect(resolve).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ messageId: 'm1' }),
      'allow',
      undefined,
    )
  })

  it('does not count when it began before the request could be read', async () => {
    await show(call(1))
    await down(action('approve'))
    await wait()
    await up(action('approve'))
    expect(resolve).not.toHaveBeenCalled()
  })

  it('does not answer the next request with the second tap', async () => {
    await show(call(1), call(2))
    await wait()
    await tap(action('approve'))
    await show(call(2))
    await tap(action('approve'))
    expect(resolve).toHaveBeenCalledOnce()
    await wait()
    await tap(action('approve'))
    expect(resolve).toHaveBeenCalledTimes(2)
  })

  it('sends one answer, whatever is pressed while it is on its way', async () => {
    resolve.mockImplementationOnce(() => new Promise(() => {}))
    await show(call(1))
    await wait()
    await tap(action('approve'))
    await tap(action('approve'))
    await tap(action('deny'))
    expect(resolve).toHaveBeenCalledOnce()
  })
})

it('stays on the request being read when another one comes', async () => {
  await show(call(5))
  expect(host.textContent).not.toContain('1 of')
  await show(call(3), call(5))
  expect(host.textContent).toContain('2 of 2')
  expect(
    host.querySelector('[data-request-key]')?.getAttribute('data-request-key'),
  ).toBe('call:s/fc-5/5')
})

it('allows for always only from the sheet that says what it allows', async () => {
  await show(call(1))
  await wait()
  await tap(action('always-allow'))
  expect(always).not.toHaveBeenCalled()
  expect(document.body.textContent).toContain(
    'Every later call, with any arguments',
  )
  await tap(action('confirm-always'))
  expect(always).not.toHaveBeenCalled()
  await wait()
  await tap(action('confirm-always'))
  expect(always).toHaveBeenCalledOnce()
  expect(resolve).not.toHaveBeenCalled()
})

describe('telling the agent what to do instead', () => {
  it('denies a function call with the words', async () => {
    await show(call(1))
    await wait()
    await write('Use staging')
    await wait()
    await tap(action('deny-with-reason'))
    expect(resolve).toHaveBeenCalledExactlyOnceWith(
      expect.anything(),
      'deny',
      'Use staging',
    )
    expect(sendMessage).not.toHaveBeenCalled()
  })

  it('denies a card with the words as its answer', async () => {
    entries = [card()]
    await show()
    await wait()
    await write('Use staging')
    await wait()
    await tap(action('deny-with-reason'))
    expect(answerAsk).toHaveBeenCalledExactlyOnceWith('s', 'q', {
      answers: [{ header: 'Permission', other: 'Use staging' }],
    })
    expect(sendMessage).not.toHaveBeenCalled()
  })

  // Sent as words, "Yes, this time" would be read as that choice.
  it('denies by its label when the words are an answer of the card', async () => {
    entries = [card()]
    await show()
    await wait()
    await write('yes, this time')
    await wait()
    await tap(action('deny-with-reason'))
    expect(answerAsk).toHaveBeenCalledExactlyOnceWith('s', 'q', {
      answers: [{ header: 'Permission', choice: 'No' }],
    })
    expect(sendMessage).toHaveBeenCalledExactlyOnceWith('yes, this time')
  })

  it('puts the words in the composer when the request goes away first', async () => {
    await show(call(1))
    await wait()
    await write('Use staging')
    await show()
    expect(host.querySelector('[data-needs-you-bar]')).toBeNull()
    expect(insert).toHaveBeenCalledExactlyOnceWith('Use staging')
  })
})

it('sends the label of the card, never words of its own', async () => {
  entries = [card()]
  await show()
  await wait()
  await tap(action('approve'))
  expect(answerAsk).toHaveBeenCalledExactlyOnceWith('s', 'q', {
    answers: [{ header: 'Permission', choice: 'Yes, this time' }],
  })
})

it('keeps the request and says why when an answer did not arrive', async () => {
  resolve.mockRejectedValueOnce(new Error('the gate is away'))
  await show(call(1))
  await wait()
  await tap(action('approve'))
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'the gate is away',
  )
  await tap(action('approve'))
  expect(resolve).toHaveBeenCalledTimes(2)
})

it('leaves the composer to somebody who is writing', async () => {
  writing = true
  await show(call(1))
  expect(host.querySelector('[data-needs-you="folded"]')).not.toBeNull()
  expect(host.querySelector('[data-hides-composer]')).toBeNull()
})

it('says a new card to a screen reader, and not those already there', async () => {
  entries = [card()]
  await show()
  expect(announce).not.toHaveBeenCalled()
  entries = [card(), card({ question_id: 'q2', asked_at: 2 })]
  await act(async () => changed())
  expect(announce).toHaveBeenCalledExactlyOnceWith(
    'Action required: Permission · Permission. Run npm test',
  )
})
