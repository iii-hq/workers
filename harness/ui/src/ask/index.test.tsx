// @vitest-environment jsdom
/** A question card takes one answer, also when the harness has no entry for it, and says when a click came too late. */
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: ({ children }: { children?: ReactNode }) => <span data-badge>{children}</span>,
  Button: ({
    children,
    type,
    disabled,
    onClick,
  }: {
    children?: ReactNode
    type?: 'button' | 'submit'
    disabled?: boolean
    onClick?: () => void
  }) => (
    <button type={type} disabled={disabled} onClick={onClick}>
      {children}
    </button>
  ),
  Checkbox: ({
    label,
    ...props
  }: {
    label?: ReactNode
    checked?: boolean
    disabled?: boolean
    onChange?: () => void
  }) => (
    <label>
      <input type="checkbox" {...props} />
      {label}
    </label>
  ),
  Input: () => <input />,
}))

import { createAskRenderer } from '.'

const MESSAGE = {
  id: 'm',
  role: 'function-call',
  functionId: 'harness::ask',
  output: {
    content: [],
    details: {
      status: 'awaiting_answer',
      question_id: 'q1',
      session_id: 's1',
      turn_id: 't1',
      questions: [{ header: 'Tree', question: 'Which tree?', options: [{ label: 'Pear' }, { label: 'Plum' }] }],
    },
  },
} as unknown as FunctionCallMessage

const LATE = 'Your last choice was not sent.'

/** `harness::ask::answer` over a harness that has no entry until the first answer writes one. */
function harness() {
  const entries: Record<string, unknown>[] = []
  const answers: unknown[] = []
  const state = { loseReply: false, failReads: false, inChat: false, settlements: [] as unknown[] }
  /** Questions the chat's composer takes. */
  const taken = new Set<string>()
  const connection = { back: () => {} }
  const call = vi.fn(async (id: string, input: Record<string, unknown>) => {
    if (id === 'harness::ask::list') {
      if (state.failReads) throw new Error('offline')
      return { entries: [...entries] }
    }
    if (id === 'harness::ask::settlements') return { settlements: state.settlements }
    if (id !== 'harness::ask::answer') throw new Error(`unexpected ${id}`)
    answers.push(input)
    if (state.inChat) {
      // Found in the conversation only: the harness keeps that and refuses.
      state.settlements = [{ question_id: input.question_id, outcome: 'answered', settled_at: 1 }]
      throw new Error('already answered')
    }
    if (entries.length > 0) throw new Error('already answered by chat')
    const picked = input.answers as { header: string; choice: string }[] | undefined
    entries.push({
      session_id: input.session_id,
      question_id: input.question_id,
      state: input.dismissed ? 'dismissed' : 'answered',
      by: input.by,
      answer_text: picked ? `${picked[0].header}: ${picked[0].choice}` : 'I dismissed your question card',
      ...(picked ? { answers: picked } : {}),
    })
    if (state.loseReply) throw new Error('The reply was lost.')
    return entries[0]
  })
  // The composer must stay out of it: what it holds goes out later, a second time.
  const compose = vi.fn(() => 'composed')
  const host = {
    iii: {
      browserId: 'tab',
      call,
      on: () => () => {},
      observe: () => () => {},
      addConnectionStateListener: (heard: (state: string) => void) => {
        connection.back = () => {
          heard('disconnected')
          heard('connected')
        }
        // As the SDK does: the state now, at once.
        heard('connected')
        return () => {}
      },
    },
    chat: {
      compose,
      answersQuestions: { takes: (_session: string, id: string) => taken.has(id), subscribe: () => () => {} },
    },
  } as unknown as Host
  return { host, entries, answers, compose, state, taken, connection }
}

let roots: Root[]
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  roots = []
})
afterEach(async () => {
  await act(async () => {
    for (const root of roots) root.unmount()
  })
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function open(host: Host) {
  const box = document.body.appendChild(document.createElement('div'))
  const root = createRoot(box)
  roots.push(root)
  await act(async () => root.render(createAskRenderer(host).tryRender(MESSAGE)))
  const press = async (name: string) => {
    const button = [...box.querySelectorAll('button')].find((each) => each.textContent === name)
    await act(async () => button?.click())
    // Longer than the card ever waited for a sign that its answer arrived.
    await act(async () => vi.advanceTimersByTimeAsync(10_000))
  }
  const tick = async (label: string) => {
    const input = [...box.querySelectorAll('label')].find((row) => row.textContent === label)?.querySelector('input')
    await act(async () => input?.click())
  }
  const answer = async (label: string) => {
    await tick(label)
    await press('Send')
  }
  const chosen = () => box.querySelector('[data-chosen]')?.textContent
  return { box, answer, tick, press, chosen }
}

it('answers a card without an entry through the harness, once', async () => {
  const { host, answers, compose } = harness()
  const card = await open(host)
  await card.answer('Pear')
  await card.answer('Plum')
  expect(answers).toEqual([
    {
      session_id: 's1',
      question_id: 'q1',
      turn_id: 't1',
      answers: [{ header: 'Tree', choice: 'Pear' }],
      by: { channel: 'chat' },
    },
  ])
  expect(compose).not.toHaveBeenCalled()
  expect(card.chosen()).toBe('Chosen: Pear')
  expect(card.box.querySelector('button')).toBeNull()
  expect(card.box.textContent).not.toContain(LATE)
})

it('shows the answer that counted, and that this one did not, when another view was first', async () => {
  const { host } = harness()
  const [first, second] = [await open(host), await open(host)]
  await first.answer('Pear')
  await second.answer('Plum')
  expect(second.chosen()).toBe('Chosen: Pear')
  expect(second.box.textContent).toContain(LATE)
})

it('closes when the harness finds the answer in the conversation only', async () => {
  const { host, state, answers } = harness()
  state.inChat = true
  const card = await open(host)
  await card.answer('Pear')
  expect(card.box.querySelector('[data-badge]')?.textContent).toBe('Answered')
  expect(card.box.textContent).toContain(LATE)
  expect(card.box.querySelector('button[type=submit]')).toBeNull()
  expect(answers).toHaveLength(1)
})

it('says so when the agent already has an answer and the person dismisses', async () => {
  const { host } = harness()
  const [first, second] = [await open(host), await open(host)]
  await first.answer('Pear')
  await second.press('Let the agent decide')
  expect(second.box.querySelector('[data-badge]')?.textContent).toBe('Answered')
  expect(second.box.textContent).toContain(LATE)
})

it('takes an answer whose reply was lost for the answer it is', async () => {
  const { host, state } = harness()
  const card = await open(host)
  state.loseReply = true
  await card.answer('Pear')
  expect(card.chosen()).toBe('Chosen: Pear')
  expect(card.box.textContent).not.toContain(LATE)
})

it('compares what counted with what was sent, not with what is ticked since', async () => {
  const { host, state } = harness()
  const card = await open(host)
  state.loseReply = true
  state.failReads = true
  await card.answer('Pear')
  await card.tick('Plum')
  state.failReads = false
  await act(async () => document.dispatchEvent(new Event('visibilitychange')))
  expect(card.chosen()).toBe('Chosen: Pear')
  expect(card.box.textContent).not.toContain(LATE)
})

it('does not pass a question cleared elsewhere, without telling the agent, for this dismissal', async () => {
  const { host, entries } = harness()
  const card = await open(host)
  entries.push({ session_id: 's1', question_id: 'q1', state: 'dismissed', by: { channel: 'chat' } })
  await card.press('Let the agent decide')
  expect(card.box.querySelector('[data-badge]')?.textContent).toBe('Dismissed')
  expect(card.box.textContent).toContain(LATE)
})

it('says nothing of the kind when its own dismissal counted', async () => {
  const { host, state } = harness()
  const card = await open(host)
  state.loseReply = true
  await card.press('Let the agent decide')
  expect(card.box.querySelector('[data-badge]')?.textContent).toBe('Dismissed')
  expect(card.box.textContent).not.toContain(LATE)
})

it('leaves a sub-agent’s question to the agent above it, and says who answered', async () => {
  const { host, entries } = harness()
  const entry = { session_id: 's1', question_id: 'q1' }
  entries.push({ ...entry, state: 'open', waits_on: 'agent' })
  const card = await open(host)
  expect(card.box.textContent).toContain('looks at it first')
  expect(card.box.querySelector('button, input')).toBeNull()
  entries[0] = {
    ...entry,
    state: 'answered',
    by: { channel: 'agent' },
    answers: [{ header: 'Tree', choice: 'Plum' }],
  }
  await act(async () => document.dispatchEvent(new Event('visibilitychange')))
  expect(card.chosen()).toBe('Chosen: Plum')
  expect(card.box.textContent).toContain('Answered by the agent')
})

it('answers a permission request itself while the composer takes the plain questions', async () => {
  const { host, entries, taken, answers } = harness()
  taken.add('another question')
  entries.push({ session_id: 's1', question_id: 'q1', state: 'open', permission: { v: 2 } })
  const card = await open(host)
  await card.tick('Pear')
  expect(card.box.querySelector('button[type=submit]')).not.toBeNull()
  await card.press('Send')
  expect(answers).toHaveLength(1)
})

it('offers another try after a failed read, also where it has nothing else to press', async () => {
  const { host, entries, taken, state } = harness()
  taken.add('q1')
  state.failReads = true
  const card = await open(host)
  expect(card.box.textContent).toContain('Could not load this question.')
  entries.push({
    session_id: 's1',
    question_id: 'q1',
    state: 'answered',
    answers: [{ header: 'Tree', choice: 'Plum' }],
  })
  state.failReads = false
  await card.press('Retry')
  expect(card.chosen()).toBe('Chosen: Plum')
})

it('hears after a lost connection that the agent above passed the question on', async () => {
  const { host, entries, connection } = harness()
  const entry = { session_id: 's1', question_id: 'q1', state: 'open' }
  entries.push({ ...entry, waits_on: 'agent' })
  const card = await open(host)
  expect(card.box.querySelector('input')).toBeNull()
  entries[0] = entry
  await act(async () => connection.back())
  expect(card.box.querySelector('input')).not.toBeNull()
})

it('says that an answer is on its way, also as a record', async () => {
  const { host, entries, taken } = harness()
  taken.add('q1')
  entries.push({ session_id: 's1', question_id: 'q1', state: 'answering' })
  const card = await open(host)
  expect(card.box.textContent).toContain('Sending your answer…')
})

it('reads the store once when it opens', async () => {
  const { host, entries } = harness()
  entries.push({ session_id: 's1', question_id: 'q1', state: 'answered' })
  await open(host)
  const reads = (host.iii.call as ReturnType<typeof vi.fn>).mock.calls.filter(([id]) => id === 'harness::ask::list')
  expect(reads).toHaveLength(1)
})

it('looks again when the person comes to a question the agent above still has', async () => {
  const { host, entries } = harness()
  const entry = { session_id: 's1', question_id: 'q1', state: 'open' }
  entries.push({ ...entry, waits_on: 'agent' })
  const card = await open(host)
  entries[0] = entry
  await act(async () => {
    card.box.querySelector('form')?.dispatchEvent(new FocusEvent('focusin', { bubbles: true }))
  })
  expect(card.box.querySelector('input')).not.toBeNull()
})
