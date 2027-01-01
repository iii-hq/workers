// @vitest-environment jsdom
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { answersQuestions } from '@/lib/question-hosts'
import type { Conversation } from '@/types/chat'

/** One answer only, and what else happens around an open question. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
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
  advanced,
  answer,
  appended,
  arrives,
  ask,
  button,
  chat,
  click,
  close,
  enter,
  field,
  noop,
  panels,
  place,
  sent,
  settle,
  settled,
  setUpTestChat,
  show,
  state,
  tree,
  type,
} from './chat-for-tests'

setUpTestChat(mocks)

describe('one answer only', () => {
  it('a second click while the first is on its way sends nothing', async () => {
    let done = noop
    answer.mockImplementation(
      (_s, entry, answers) =>
        new Promise((resolve) => {
          done = () =>
            resolve(settle(entry.questionId, { answers, outcome: 'answered' }))
        }),
    )
    await show(chat, ['a', 'b'])
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    await click('Pear')
    await act(async () => {
      button('Submit answer').click()
      button('Submit answer').click()
      button('Submit answer', 1).click()
    })
    expect(button('Submitting…', 1).disabled).toBe(true)
    expect(field().getAttribute('contenteditable')).toBe('false')
    expect(answer).toHaveBeenCalledTimes(1)
    await act(async () => done())
    await settled()
    expect(panels()).toHaveLength(0)
    expect(state.draft).toBe('half a thought')
  })

  it('a lost reply closes the question, and the words are not said twice', async () => {
    answer.mockImplementation(async (_s, entry, answers) => {
      settle(entry.questionId, { answers, outcome: 'answered' })
      throw new Error('timed out')
    })
    await show()
    await arrives(ask())
    await type('a fig')
    await enter()
    expect(panels()).toHaveLength(0)
    expect(answer).toHaveBeenCalledTimes(1)
    expect(state.draft).toBe('half a thought')
  })

  it('an answer that never arrived keeps its words for another try', async () => {
    answer.mockRejectedValueOnce(new Error('no connection'))
    await show()
    await arrives(ask())
    await type('a fig')
    await enter()
    expect(panels()[0].querySelector('[role=alert]')?.textContent).toContain(
      'no connection',
    )
    expect(field().textContent).toBe('a fig')
    await enter()
    expect(answer).toHaveBeenCalledTimes(2)
    expect(panels()).toHaveLength(0)
  })

  // Prevents: a box that stays on "Submitting…" after another chat.
  it('an answer that fails after the chat was left can be sent again', async () => {
    let fail = (_: Error) => {}
    answer.mockReturnValueOnce(
      new Promise((_, reject) => {
        fail = reject
      }),
    )
    await show()
    await arrives(ask())
    await type('a fig')
    await enter()
    await show(chat, [])
    await show()
    await act(async () => fail(new Error('timed out')))
    await settled()
    expect(panels()[0].querySelector('[role=alert]')?.textContent).toContain(
      'timed out',
    )
    await enter()
    expect(answer).toHaveBeenCalledTimes(2)
  })

  it('“already answered” just goes', async () => {
    await show()
    await arrives(ask())
    settle('q1', { answers: [{ header: 'Tree', choice: 'Plum' }] })
    await click('Pear')
    await advanced()
    await settled()
    expect(panels()).toHaveLength(0)
    expect(state.draft).toBe('half a thought')
    expect(document.querySelector('footer')?.textContent).toContain(
      'Already settled. Your last choice was not sent.',
    )
    await click('Dismiss notice')
    expect(document.querySelector('footer')?.textContent).not.toContain(
      'Already settled',
    )
  })
})

describe('around the question', () => {
  it('the X closes it, and what was typed joins the message', async () => {
    await show()
    await arrives(ask())
    await type('hm')
    await click('Dismiss question')
    await settled()
    expect(close).toHaveBeenCalledTimes(1)
    expect(panels()).toHaveLength(0)
    expect(state.draft).toBe('half a thought\n\nhm')
  })

  it('has no X where the waiting agent could not be told', async () => {
    await show()
    await arrives(ask({ deliverTo: 'claude-code', kind: 'security' }))
    expect(button('Dismiss question')).toBeUndefined()
  })

  it('an Enter pressed twice does not send the message that came back', async () => {
    await show()
    await arrives(ask())
    await type('a fig')
    // The half second it is held for, let go by hand: a busy machine would
    // have used it up before the second Enter.
    const setTimer = globalThis.setTimeout
    let letGo = noop
    vi.stubGlobal('setTimeout', (run: () => void, ms?: number) => {
      if (ms !== 500) return setTimer(run, ms)
      letGo = run
      return 0
    })
    await enter()
    await enter()
    expect(field().textContent).toBe('half a thought')
    expect(appended).not.toHaveBeenCalled()
    await act(async () => letGo())
    await enter()
    expect(appended.mock.calls[0][1].content).toBe('half a thought')
  })

  it('tells a card whether this chat answers for it', async () => {
    await show()
    expect(answersQuestions.takes('s-1', 'q1')).toBe(false)
    await arrives(ask())
    expect(answersQuestions.takes('s-1', 'q1')).toBe(true)
    // A permission request isn't among the stored plain questions.
    expect(answersQuestions.takes('s-1', 'permission')).toBe(false)
    await show({
      ...chat,
      sessionMetadata: { read_only: true },
    } as Conversation)
    expect(answersQuestions.takes('s-1', 'q1')).toBe(false)
    expect(panels()).toHaveLength(0)
  })

  it('keys pick, a held key once, and folded away nothing is picked', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    // Where the browser sends a key: to what has the focus.
    const press = (init: KeyboardEventInit) =>
      act(async () => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: '2',
            code: 'Digit2',
            bubbles: true,
            cancelable: true,
            ...init,
          }),
        )
      })
    const row = panels()[0].querySelector('[aria-expanded]') as HTMLElement
    await act(async () => {
      row.focus()
      row.click()
    })
    // One row: nothing to press but unfold and dismiss.
    expect(panels()[0].querySelectorAll('button')).toHaveLength(2)
    expect(panels()[0].textContent).not.toContain('unsent message')
    await press({})
    await advanced()
    expect(panels()[0].textContent).toContain('1/2')
    await act(async () => row.click())
    // The caret nowhere: the digit is somebody's text.
    await act(async () => row.blur())
    await press({})
    await advanced()
    expect(panels()[0].textContent).toContain('Which tree?')
    const option = panels()[0].querySelector('fieldset button') as HTMLElement
    await act(async () => option.focus())
    await press({ repeat: true })
    await advanced()
    expect(panels()[0].textContent).toContain('Which tree?')
    await press({})
    await advanced()
    expect(panels()[0].textContent).toContain('Where?')
    const next = panels()[0].querySelector('fieldset button')
    expect(document.activeElement).toBe(next)
    await press({ key: '1', code: 'Digit1' })
    await advanced()
    expect(sent()).toEqual([
      [
        { header: 'Tree', choice: 'Plum' },
        { header: 'Place', choice: 'Pear' },
      ],
    ])
  })

  it('a held Enter sends the answer, and not what comes after it', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    await click('Plum')
    await advanced()
    await click('Previous question')
    await enter()
    expect(panels()[0].textContent).toContain('Where?')
    await type('by the gate')
    await enter(0, { repeat: true })
    expect(answer).not.toHaveBeenCalled()
    await enter()
    expect(answer).toHaveBeenCalledTimes(1)
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700))
    })
    await enter(0, { repeat: true })
    expect(appended).not.toHaveBeenCalled()
    await enter()
    expect(appended).toHaveBeenCalledTimes(1)
  })
})
