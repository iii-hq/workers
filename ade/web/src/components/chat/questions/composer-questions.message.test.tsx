// @vitest-environment jsdom
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import {
  attachToComposer,
  claimDraftSend,
  insertIntoComposer,
  sendDraftWhenReady,
} from '@/lib/composer-insert'

/** While a question is open, everything meant for the message reaches the
 *  message, and nothing of it the answer. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  call: vi.fn(async (): Promise<unknown> => null),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('../ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('../MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import {
  answer,
  appended,
  arrives,
  ask,
  chat,
  enter,
  extras,
  field,
  hold,
  isOpen,
  letGo,
  panels,
  pause,
  rings,
  sent,
  settle,
  settled,
  setUpTestChat,
  show,
  state,
  type,
} from './chat-for-tests'

setUpTestChat(mocks)

/** A question open, its answer half typed. */
const halfAnswered = async (conversation = chat, views = ['a']) => {
  await show(conversation, views)
  await arrives(ask())
  await type('a fi')
}
const half = (at = 0) => expect(field(at).textContent).toBe('a fi')
const closes = async () => {
  settle('q1', { outcome: 'withdrawn' })
  await rings()
}
const said = () => appended.mock.calls.map((call) => call[1].content)

describe('what a page hands over', () => {
  it('joins the message: text, a reference in its sentence, files', async () => {
    await halfAnswered()
    await act(async () => {
      insertIntoComposer('A picked element')
      insertIntoComposer('#file(a.ts:1-3)', { inline: true })
      attachToComposer([new File(['x'], 'plan.txt', { type: 'text/plain' })])
    })
    await settled()
    half()
    expect(state.draft).toBe(
      'half a thought\nA picked element #file(a.ts:1-3) ',
    )
    expect(state.files).toMatchObject([{ name: 'plan.txt' }])
    expect(panels()[0].textContent).toContain('Your unsent message is kept')
    await closes()
    expect(field().textContent).toContain('A picked element')
    expect(field().textContent).toContain('a fi')
  })

  it('is said to be kept, also when there was no message before', async () => {
    state.draft = ''
    await show()
    await arrives(ask())
    expect(panels()[0].textContent).not.toContain('is kept')
    await act(async () => insertIntoComposer('A picked element'))
    expect(state.draft).toBe('A picked element')
    expect(panels()[0].textContent).toContain('is kept')
  })

  it('reaches this chat, also where only an option counts', async () => {
    await show()
    const { freeText, ...rest } = ask().questions[0]
    void freeText
    await arrives(ask({ questions: [{ ...rest, freeText: false }] }))
    await act(async () => insertIntoComposer('A picked element'))
    expect(state.draft).toContain('A picked element')
  })

  it('that sends itself waits, or it would be taken for the answer', async () => {
    await halfAnswered()
    await act(async () =>
      insertIntoComposer('Start the tour', { submit: true }),
    )
    await pause(600)
    half()
    expect(said()).not.toContain('Start the tour')
    expect(isOpen('q1')).toBe(true)
    await enter()
    expect(sent()).toEqual([[{ header: 'Tree', other: 'a fi' }]])
    await pause(600)
    expect(said()).toContain('Start the tour')
    expect(state.draft).toBe('half a thought')
  })

  it('that sends itself goes at once while a worker’s agent asks', async () => {
    await show()
    await arrives(ask({ deliverTo: 'claude-code' }))
    await type('a fi')
    await act(async () =>
      insertIntoComposer('Start the tour', { submit: true }),
    )
    await settled()
    half()
    expect(said()).toContain('Start the tour')
    expect(isOpen('q1')).toBe(true)
  })
})

describe('sends that wait', () => {
  it('for the chat to load go out only if no question is open', async () => {
    const loading = { ...chat, hydrated: false } as typeof chat
    await show(loading)
    await enter()
    hold()
    await arrives(ask())
    await show(chat)
    expect(said()).toEqual([])
    await letGo()
    expect(panels()).toHaveLength(1)
    expect(said()).toEqual([])
    expect(state.draft).toBe('half a thought')
  })

  it('stay out of the answer box and go with the chat’s composer', async () => {
    // No model yet: a send of its own has to wait beside the draft.
    await show({ ...chat, model: null })
    await act(async () => insertIntoComposer('Later', { submit: true }))
    await arrives(ask())
    expect(field().textContent).toBe('')
    await type('a fi')
    await show(chat)
    half()
    expect(answer).not.toHaveBeenCalled()
    expect(said()).not.toContain('Later')
    await closes()
    // The half second in which a second Enter is ignored holds it too.
    await pause(600)
    expect(said()).toContain('Later')
  })

  it('leave a decided send of the draft unclaimed', async () => {
    await halfAnswered()
    sendDraftWhenReady('s-1', 'half a thought')
    await show(chat)
    await settled()
    half()
    expect(claimDraftSend('s-1')).toBe('half a thought')
  })
})

describe('a message that comes back', () => {
  const queueing = () => {
    extras.queueMessage = vi.fn(async () => {})
    extras.removeQueued = vi.fn(async () => true)
    extras.listQueued = vi.fn(async () => [])
    extras.abortRun = vi.fn(async () => {})
  }
  const working = { ...chat, status: 'working' } as typeof chat

  it('because it was refused, leaves the half-typed answer alone', async () => {
    // An imported chat whose state can't be read turns its send away.
    const refusals: (() => void)[] = []
    const imported = {
      ...chat,
      workingDir: '/a',
      sessionMetadata: { external_source: 'codex' },
    } as typeof chat
    await show(imported)
    await settled()
    mocks.call.mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          refusals.push(() => reject(new Error('gone')))
        }),
    )
    await type('sent just before')
    await enter()
    state.draft = ''
    await arrives(ask())
    await type('a fi')
    const box = field()
    mocks.call.mockImplementation(async () => null)
    await act(async () => {
      for (const refuse of refusals) refuse()
    })
    await settled()
    expect(state.draft).toBe('sent just before')
    half()
    expect(field()).toBe(box)
    await enter()
    expect(sent()).toEqual([[{ header: 'Tree', other: 'a fi' }]])
    expect(field().textContent).toBe('sent just before')
  })

  it('because of Stop, leaves it alone too, in both views', async () => {
    queueing()
    await show(working, ['a', 'b'])
    await type('queued words')
    await enter()
    state.draft = ''
    await arrives(ask())
    await type('a fi')
    const stop = document.querySelector<HTMLElement>(
      'footer [aria-label="stop generating"]',
    )
    await act(async () => stop?.click())
    await settled()
    expect(extras.removeQueued).toHaveBeenCalled()
    expect(state.draft).toBe('queued words')
    half()
    await closes()
    for (const at of [0, 1]) {
      expect(field(at).textContent).toContain('queued words')
    }
  })

  it('being edited in the box when the question arrives, is not lost', async () => {
    queueing()
    await show(working)
    await type('queued words')
    await enter()
    state.draft = ''
    await act(async () =>
      document.querySelector<HTMLElement>('[aria-label="Edit"]')?.click(),
    )
    await settled()
    expect(field().textContent).toBe('queued words')
    await type('queued words, edited')
    await arrives(ask())
    await settled()
    expect(panels()).toHaveLength(1)
    expect(field().textContent).toBe('')
    expect(state.draft).toBe('queued words, edited')
    // Nor does the box step through the queue.
    await act(async () => {
      field().dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'ArrowUp',
          code: 'ArrowUp',
          keyCode: 38,
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    expect(field().textContent).toBe('')
  })
})

it('a lost connection, which reads the chat again, leaves the answer alone', async () => {
  await halfAnswered()
  const box = field()
  await show({ ...chat, hydrated: false } as typeof chat)
  half()
  expect(field()).toBe(box)
})

it('a second view shows what was typed in the first before it takes the caret', async () => {
  await halfAnswered(chat, ['a', 'b'])
  expect(field(1).textContent).toBe('')
  await act(async () => {
    field(1).dispatchEvent(new FocusEvent('focusin', { bubbles: true }))
  })
  half(1)
  await type('a fig', 1)
  await enter(1)
  expect(sent()).toEqual([[{ header: 'Tree', other: 'a fig' }]])
  expect(state.draft).toBe('half a thought')
})
