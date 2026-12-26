// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { clearTurnStartsForTests, noteTurnStart } from '@/lib/turn-starts'
import { registerExtRenderer } from '@/lib/ui-slots'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message as MessageType,
  ThoughtMessage,
} from '@/types/chat'

/** Every message drawn since the last `drawn.length = 0`, by id. */
const { drawn, copied } = vi.hoisted(() => ({
  drawn: [] as string[],
  copied: [] as string[],
}))
vi.mock('./Message', async (original) => {
  const actual = await original<typeof import('./Message')>()
  return {
    ...actual,
    Message: (props: ComponentProps<typeof actual.Message>) => {
      drawn.push(props.message.id)
      return <actual.Message {...props} />
    },
  }
})
vi.mock('@/lib/clipboard', () => ({
  copyTextToClipboard: async (text: string) => {
    copied.push(text)
    return true
  },
}))

import { MessageList } from './MessageList'

const user = (id: string, createdAt = 1): MessageType => ({
  id,
  role: 'user',
  content: `Question ${id}`,
  createdAt,
})
const reply = (
  id: string,
  extra: Partial<AssistantMessage> = {},
): AssistantMessage => ({
  id,
  role: 'assistant',
  content: `Reply ${id}`,
  stopReason: 'end',
  createdAt: 5_001,
  ...extra,
})
const call = (
  id: string,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId: 'shell::run',
  functionCallId: `fc_${id}`,
  sessionId: 's_1',
  input: { command: id },
  output: { ok: true },
  createdAt: 2,
  ...extra,
})
const thought = (id: string): ThoughtMessage => ({
  id,
  role: 'thought',
  content: `Thinking ${id}`,
  durationMs: 1_000,
  createdAt: 2,
})
const fired = (id: string): MessageType => ({
  id,
  role: 'system',
  kind: 'observer-fired',
  content: 'build finished',
  observer: {
    observer_id: 'obs_1',
    target: 'harness::send',
    once: false,
    retired: false,
    fired_at: 1,
  },
  createdAt: 1,
})
const observer: SessionObserverInfo = {
  id: 'obs_1',
  functionId: 'build::finished',
  args: { branch: 'release' },
  delivery: { kind: 'notify' },
}

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollTo ??= () => {}
  drawn.length = 0
  copied.length = 0
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(() => root.unmount())
  host.remove()
  clearTurnStartsForTests()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

type ListProps = Omit<ComponentProps<typeof MessageList>, 'messages'>

/** Draws the list and says which messages that drew. */
async function draw(messages: MessageType[], props: ListProps = {}) {
  drawn.length = 0
  await act(() =>
    root.render(
      <TooltipProvider>
        <MessageList messages={messages} {...props} />
      </TooltipProvider>,
    ),
  )
  return [...drawn]
}

/** Twice: the first draw after a row arrives also ends its entry. */
async function settle(messages: MessageType[], props: ListProps = {}) {
  await draw(messages, props)
  await draw([...messages], props)
}

const group = () => host.querySelector('[data-function-call-group]')
const row = (id: string) => host.querySelector(`[data-message-row="${id}"]`)

describe('a reply being written', () => {
  const history: MessageType[] = [
    user('u1'),
    reply('intro', { stopReason: 'function_call' }),
    call('c1'),
    call('c2', {
      functionId: 'coder::create-file',
      input: { files: [{ path: 'a.ts', content: 'a' }] },
    }),
    reply('progress', { stopReason: 'function_call' }),
    fired('fire1'),
    thought('t1'),
    thought('t2'),
    call('c3'),
    reply('answer'),
    user('u2'),
  ]
  const streaming = (words: number) => [
    ...history,
    reply('live', { content: 'word '.repeat(words), streaming: true }),
  ]
  // As ChatView passes them: some are new on every draw.
  const props = (): ListProps => ({
    agentName: 'Agent',
    sessionId: 's_1',
    spawnContext: { title: 'Chat', model: null },
    turnVisualPhase: 'answering',
    observersById: new Map([['obs_1', { ...observer }]]),
    awaitingQuestionIds: ['c3'],
  })

  it('draws only its own row', async () => {
    await settle(streaming(1), props())
    const redrawn: string[] = []
    for (let words = 2; words <= 11; words++) {
      redrawn.push(...(await draw(streaming(words), props())))
    }
    expect(redrawn).toEqual(Array(10).fill('live'))
  })

  it('leaves rows alone whose data was read again and is the same', async () => {
    await settle(streaming(1), props())
    expect(await draw(structuredClone(streaming(1)), props())).toEqual([])
  })
})

it('a row stays the same one when older history lands above it', async () => {
  await settle([user('u2'), reply('a2')])
  const before = row('a2')
  await settle([user('u1'), reply('a1'), user('u2'), reply('a2')])
  expect(before).not.toBeNull()
  expect(row('a2')).toBe(before)
})

describe('a row draws again when', () => {
  it('a call settles', async () => {
    const running = call('c1', { running: true, output: undefined })
    await settle([user('u1'), running], { turnVisualPhase: 'calling' })
    expect(group()?.getAttribute('data-live')).toBe('true')

    await draw([user('u1'), call('c1', { output: { error: 'no' } })], {
      turnVisualPhase: 'calling',
    })
    expect(group()?.getAttribute('data-live')).toBe('false')
    expect(host.querySelector('[data-failed-count="1"]')).not.toBeNull()
  })

  it('a call asks for approval, and once it can be answered', async () => {
    const actions = '[data-approval-actions]'
    const running = call('c1', { running: true, output: undefined })
    const pending = call('c1', { pendingApproval: true, output: undefined })
    const first = vi.fn(async () => {})
    const second = vi.fn(async () => {})
    await settle([user('u1'), running], { onResolveApproval: first })
    expect(host.querySelector(actions)).toBeNull()

    await settle([user('u1'), pending], { onResolveApproval: first })
    expect(host.querySelector(actions)).not.toBeNull()

    await draw([user('u1'), pending], { onResolveApproval: second })
    await act(async () =>
      host.querySelector<HTMLElement>(`${actions} button`)?.click(),
    )
    expect(first).not.toHaveBeenCalled()
    expect(second).toHaveBeenCalledOnce()
  })

  it('its observer registers', async () => {
    const messages = [fired('fire1'), user('u1')]
    await settle(messages, { observersById: new Map() })
    expect(host.textContent).not.toContain('build::finished')

    await draw(messages, { observersById: new Map([['obs_1', observer]]) })
    expect(host.textContent).toContain('build::finished')
  })

  it('its header changes', async () => {
    const messages = [user('u1'), reply('a1')]
    await settle(messages, { agentName: 'Ada' })
    expect(row('a1')?.textContent).toContain('Ada')

    await draw(messages, { agentName: 'Grace' })
    expect(row('a1')?.textContent).toContain('Grace')

    // An older reply by the same author takes the header over.
    await draw([user('u0'), reply('a0'), ...messages], { agentName: 'Grace' })
    expect(row('a0')?.textContent).toContain('Grace')
    expect(row('a1')?.textContent).not.toContain('Grace')
  })

  it("its turn's duration changes", async () => {
    const answer = reply('a1')
    await settle([user('u1', 1), answer])
    expect(row('a1')?.textContent).toContain('5s')

    await draw([user('u1', 3_001), answer])
    expect(row('a1')?.textContent).toContain('2s')
  })

  it("its turn's start, noted outside the transcript, is known", async () => {
    const messages = [user('u1', 1), reply('e_turn_1_assistant')]
    await settle(messages)
    expect(row('e_turn_1_assistant')?.textContent).toContain('5s')

    noteTurnStart('turn', 2_001)
    await draw([...messages])
    expect(row('e_turn_1_assistant')?.textContent).toContain('3s')
  })

  it('its reply time needs a date after midnight', async () => {
    vi.useFakeTimers({ now: new Date(2026, 4, 5, 23, 59) })
    const at = new Date(2026, 4, 5, 18, 45).getTime()
    const messages = [
      user('u1', at - 5_000),
      reply('a1', { createdAt: at }),
      user('u2', at),
    ]
    const live = (content: string) =>
      reply('live', { content, streaming: true })
    await settle([...messages, live('One')])
    expect(row('a1')?.textContent).toContain('6:45 PM')
    expect(row('a1')?.textContent).not.toContain('May 5')

    await act(() => vi.advanceTimersByTimeAsync(120_000))
    expect(await draw([...messages, live('One two')])).toEqual(['live'])
    expect(row('a1')?.textContent).toContain('May 5, 6:45 PM')
  })

  it('older history merges into its group', async () => {
    const messages = [call('c2'), reply('a1')]
    await settle(messages)
    expect(group()?.getAttribute('data-function-call-count')).toBe('1')

    await draw([call('c0'), call('c1'), ...messages])
    expect(host.querySelectorAll('[data-function-call-group]')).toHaveLength(1)
    expect(group()?.getAttribute('data-function-call-count')).toBe('3')
  })

  it('calls after a reply have to go into its copy', async () => {
    const messages = [user('u1'), reply('a1')]
    const copy = async () => {
      await act(async () =>
        row('a1')
          ?.querySelector<HTMLElement>('[data-message-action="copy"]')
          ?.click(),
      )
      return copied.at(-1)
    }
    await settle(messages)
    expect(await copy()).toBe('Reply a1')

    await settle([...messages, call('late')])
    expect(await copy()).toContain('"command": "late"')

    await draw([...messages, call('late', { input: { command: 'fixed' } })])
    expect(await copy()).toContain('"command": "fixed"')
  })

  it('a worker that hides a secret arrives: the copy hides it too', async () => {
    await settle([user('u1'), reply('a1'), call('c1')])
    const off = registerExtRenderer({
      scope: 'shell',
      path: 'shell/page.js',
      renderer: {
        id: 'shell/page.js#test',
        isMatch: (id) => id === 'shell::run',
        tryRender: () => null,
        redactRaw: () => 'hidden',
      },
    })
    await settle([user('u1'), reply('a1'), call('c1')])
    await act(async () =>
      row('a1')
        ?.querySelector<HTMLElement>('[data-message-action="copy"]')
        ?.click(),
    )
    off()
    expect(copied.at(-1)).toContain('hidden')
    expect(copied.at(-1)).not.toContain('c1')
  })

  it('the agent moves on: a group watched live folds', async () => {
    const live = { turnVisualPhase: 'calling' as const }
    await settle(
      [
        user('u1'),
        call('c1', { running: true }),
        call('c2', { running: true }),
      ],
      live,
    )
    const done = [user('u1'), call('c1'), call('c2')]
    await settle(done, live)
    expect(group()?.getAttribute('data-expanded')).toBe('true')

    await draw([...done, reply('a1')], live)
    expect(group()?.getAttribute('data-expanded')).toBe('false')
  })

  it('a focus target sits folded in its group', async () => {
    const messages = [call('c1'), call('c2'), call('c3'), reply('a1')]
    await settle(messages)
    expect(row('c1')).toBeNull()

    await draw(messages, { focusMessageId: 'c1' })
    expect(row('c1')).not.toBeNull()
    expect(group()?.getAttribute('data-expanded')).toBe('true')
    // A line between calls that stand under one another.
    const stacked = [...host.querySelectorAll('.chat-activity-item')].map(
      (item) => item.getAttribute('data-stacked'),
    )
    expect(stacked).toEqual(['false', 'true', 'true'])
  })

  it('a question starts to wait for the person', async () => {
    const messages = [call('ask'), call('c2'), reply('a1')]
    await settle(messages)
    expect(row('ask')).toBeNull()

    await draw(messages, { awaitingQuestionIds: ['ask'] })
    expect(row('ask')).not.toBeNull()
  })

  it('a thought joins the one before it', async () => {
    await settle([call('c1'), thought('t1')])
    await draw([call('c1'), thought('t1'), thought('t2')])
    expect(row('t1')?.textContent).toContain('Thought for 2s')
  })
})
