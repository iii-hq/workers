// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DESKTOP_POINTER_QUERY } from '@/hooks/use-media-query'
import { insertIntoComposer } from '@/lib/composer-insert'
import { saveSendKey } from '@/lib/send-key'

/** A question never takes the composer from under the person's hands. */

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
  answer,
  appended,
  arrives,
  ask,
  cardWaits,
  click,
  enter,
  field,
  isOpen,
  panels,
  place,
  rings,
  settle,
  settled,
  setUpTestChat,
  show,
  state,
  strike,
  tree,
  type,
} from './chat-for-tests'

setUpTestChat(mocks)

// The guard's clock is the test's: on a busy machine a real wait runs over.
let now = 0
let timers: { run: () => void; at: number }[] = []
beforeEach(() => {
  const setTimer = globalThis.setTimeout
  now = Date.now()
  timers = []
  vi.spyOn(Date, 'now').mockImplementation(() => now)
  vi.stubGlobal('setTimeout', (run: () => void, ms = 0) => {
    // Up to the guard's 1.5 s; everything shorter than 100 ms runs as ever.
    if (ms < 100 || ms > 1500) return setTimer(run, ms)
    timers.push({ run, at: now + ms })
    // What Node's own timers have, for a request that starts meanwhile.
    return { ref: () => {}, unref: () => {}, refresh: () => {} }
  })
})
afterEach(() => vi.mocked(Date.now).mockRestore())
const jump = (ms: number) => {
  now += ms
  const due = timers.filter(({ at }) => at <= now)
  timers = timers.filter(({ at }) => at > now)
  for (const { run } of due) run()
}
/** The page runs, and nobody types. */
const pause = (ms: number) =>
  act(async () => {
    for (let left = ms; left > 0; left -= 100) jump(Math.min(left, 100))
  })
/** The page is stuck: the time goes by, and it hears of nothing. */
const stall = (ms: number) => act(async () => jump(ms))

/** A key in the box, stamped as browsers do it: `ms` from now. */
const press = async (key: string, ms = 0, init: KeyboardEventInit = {}) => {
  const event = new KeyboardEvent('keydown', {
    key,
    code: key,
    keyCode: key === 'Enter' ? 13 : 0,
    bubbles: true,
    cancelable: true,
    ...init,
  })
  Object.defineProperty(event, 'timeStamp', { value: performance.now() + ms })
  await act(async () => void field().dispatchEvent(event))
  await settled()
}
const footer = () => document.querySelector('footer')?.textContent

// Prevents: the rest of a message that goes to the agent as the answer.
describe('somebody who types on without looking', () => {
  const comesMidway = async () => {
    await show()
    await strike('t')
    await press('t')
    await arrives(ask())
    await pause(1500)
    expect(panels()).toHaveLength(1)
    await press('r', 300)
    await type('the rest of my message')
  }

  it('sends nothing with the first Enter, and is told why', async () => {
    await comesMidway()
    await press('Enter', 900)
    expect(answer).not.toHaveBeenCalled()
    expect(field().textContent).toBe('the rest of my message')
    expect(footer()).toContain('This question came while you were writing.')
    await press('Enter', 1200)
    expect(answer).toHaveBeenCalledTimes(1)
  })

  it('confirms a word with Enter, and still means the message', async () => {
    await comesMidway()
    await press('Enter', 600, { isComposing: true })
    expect(footer()).not.toContain('This question came')
    await press('Enter', 900)
    expect(answer).not.toHaveBeenCalled()
    expect(footer()).toContain('This question came while you were writing.')
  })

  it('may have been answering another question, which this one replaced', async () => {
    await show()
    await arrives(
      ask(),
      ask({ questionId: 'q2', askedAt: 2, questions: [place] }),
    )
    await press('p')
    await type('a pear, I')
    await pause(1500)
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    expect(panels()[0].textContent).toContain('Where?')
    await press('t', 300)
    await type('think')
    await press('Enter', 600)
    expect(answer).not.toHaveBeenCalled()
  })

  it('sends with the key that is set, held and let go again', async () => {
    saveSendKey('mod-enter')
    await show()
    await arrives(ask())
    await strike('g')
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    const chord = async (ms: number) => {
      await press('Control', ms, { ctrlKey: true })
      await press('Enter', ms + 20, { ctrlKey: true })
    }
    await chord(0)
    expect(appended).not.toHaveBeenCalled()
    expect(footer()).toMatch(/Press ctrl\+(↵|enter) again/i)
    await chord(700)
    expect(appended).toHaveBeenCalledTimes(1)
  })

  it('has seen it after a pause: one Enter answers', async () => {
    await comesMidway()
    await press('Enter', 2000)
    expect(answer).toHaveBeenCalledTimes(1)
  })

  it('has no message to go on with: one Enter answers', async () => {
    state.draft = ''
    await comesMidway()
    await press('Enter', 900)
    expect(answer).toHaveBeenCalledTimes(1)
  })

  it('hears why Enter waits after the question closed elsewhere', async () => {
    await show()
    await arrives(ask())
    await strike('g')
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    expect(field().textContent).toBe('half a thought')
    await press('Enter')
    expect(appended).not.toHaveBeenCalled()
    expect(footer()).toContain('The question closed. Press Enter again')
    await press('Enter', 600)
    expect(appended).toHaveBeenCalledTimes(1)
  })
})

// Prevents: letters that land in the answer although they were meant for the
// message, and an Enter that sends them.
describe('a question that comes over a written message', () => {
  const shell = () => document.querySelector('.composer-shell')

  it('waits in a chat just opened, whose box had the caret from the start', async () => {
    await show()
    await press('t')
    await arrives(ask())
    expect(panels()).toHaveLength(0)
    await type('half a thought, and the rest')
    expect(state.draft).toBe('half a thought, and the rest')
    await pause(1500)
    expect(panels()).toHaveLength(1)
  })

  it('leaves the caret out of its box until they go there', async () => {
    await show()
    field().focus()
    await arrives(ask({ questions: [tree, place] }))
    expect(panels()).toHaveLength(1)
    expect(document.activeElement).toBe(shell())
    expect(shell()?.getAttribute('aria-label')).toMatch(/^The agent asks/)
    // Drawn anew, it still waits.
    await rings()
    expect(document.activeElement).toBe(shell())
    field().focus()
    await type('a fig')
    await click('Next question')
    await settled()
    expect(document.activeElement).toBe(field())
  })

  it('gives the caret back with the message when it closes elsewhere', async () => {
    // At a desk: on a phone that would bring the keyboard up again.
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query === DESKTOP_POINTER_QUERY,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    await show()
    field().focus()
    await arrives(ask())
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    await settled()
    expect(field().textContent).toBe('half a thought')
    expect(document.activeElement).toBe(field())
  })

  it('takes the caret when there is no message', async () => {
    state.draft = ''
    await show()
    field().focus()
    await arrives(ask())
    expect(document.activeElement).toBe(field())
  })
})

describe('a question that arrives while the person types', () => {
  it('waits until they pause, and the message is set aside whole', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    expect(panels()).toHaveLength(0)
    await pause(900)
    await type('half a thought, and the rest')
    await strike('t')
    await pause(900)
    // 1.8 s after it arrived, 0.9 s after the last key.
    expect(panels()).toHaveLength(0)
    expect(field().textContent).toBe('half a thought, and the rest')
    await pause(800)
    expect(panels()).toHaveLength(1)
    expect(field().textContent).toBe('')
    expect(state.draft).toBe('half a thought, and the rest')
  })

  it.each([1600, 5000])(
    'waits although the page was stuck for %i ms: nobody paused',
    async (ms) => {
      await show()
      await strike('t')
      await stall(ms)
      await arrives(ask())
      expect(panels()).toHaveLength(0)
      // Held already, and stuck once more.
      await stall(ms)
      expect(panels()).toHaveLength(0)
      await type('half a thought, and the rest')
      expect(state.draft).toBe('half a thought, and the rest')
      await strike('t')
      await pause(1500)
      expect(panels()).toHaveLength(1)
    },
  )

  it('is not answered by an Enter from before it was there', async () => {
    await show()
    const early = new KeyboardEvent('keydown', {
      key: 'Enter',
      code: 'Enter',
      keyCode: 13,
      bubbles: true,
      cancelable: true,
    })
    // As browsers stamp it; jsdom counts from another start.
    Object.defineProperty(early, 'timeStamp', { value: performance.now() })
    await arrives(ask())
    await type('a fig')
    await act(async () => void field().dispatchEvent(early))
    expect(answer).not.toHaveBeenCalled()
    expect(footer()).toContain('This question came while you were writing.')
    await enter()
    expect(answer).toHaveBeenCalledTimes(1)
  })

  it('answered here, lets the next message go without a pause', async () => {
    await show()
    await arrives(ask())
    await type('a fig')
    await enter()
    expect(panels()).toHaveLength(0)
    await strike('g')
    await pause(600)
    await type('the next message')
    await strike('e')
    await enter()
    expect(appended).toHaveBeenCalledTimes(1)
  })

  it('that closes before it was shown lets go what a page sent meanwhile', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    await act(async () =>
      insertIntoComposer('Start the tour', { submit: true }),
    )
    expect(appended).not.toHaveBeenCalled()
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    await pause(600)
    expect(appended.mock.calls.map((call) => call[1].content)).toContain(
      'Start the tour',
    )
  })

  it('comes when the person sends, and their message stays unsent', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    await enter(0, { shiftKey: true })
    expect(panels()).toHaveLength(0)
    await type('half a thought, whole now')
    await enter()
    // Sent now, the harness would take it for the answer.
    expect(appended).not.toHaveBeenCalled()
    expect(isOpen('q1')).toBe(true)
    expect(panels()).toHaveLength(1)
    expect(field().textContent).toBe('')
    expect(state.draft).toBe('half a thought, whole now')
  })

  // Prevents: Claude Code going on with an answer nobody gave.
  it('keeps the message back when the question is a worker’s, too', async () => {
    await show()
    await strike('t')
    await arrives(ask({ deliverTo: 'claude-code' }))
    await enter()
    expect(appended).not.toHaveBeenCalled()
    expect(answer).not.toHaveBeenCalled()
    expect(panels()).toHaveLength(1)
    expect(state.draft).toBe('half a thought')
  })

  it('keeps it back while Claude Code asks for a permission, and says why', async () => {
    await show()
    await strike('t')
    await cardWaits(true)
    await enter()
    expect(appended).not.toHaveBeenCalled()
    expect(state.draft).toBe('half a thought')
    expect(footer()).toContain('Claude Code waits for your answer in the chat.')
    await cardWaits(false)
    expect(footer()).not.toContain('Claude Code waits')
    expect(appended).not.toHaveBeenCalled()
    await enter()
    expect(appended.mock.calls[0][1].content).toBe('half a thought')
  })

  it('lets a page’s own message go once the card is answered', async () => {
    await show()
    await cardWaits(true)
    await act(async () =>
      insertIntoComposer('Start the tour', { submit: true }),
    )
    await settled()
    expect(appended).not.toHaveBeenCalled()
    await cardWaits(false)
    expect(appended.mock.calls.map((call) => call[1].content)).toContain(
      'Start the tour',
    )
  })

  it('of an agent that works on lets the message go', async () => {
    await show()
    await strike('t')
    await arrives(ask({ deliverTo: 'claude-code', keepWorking: true }))
    await enter()
    expect(appended.mock.calls[0][1].content).toBe('half a thought')
  })

  it('keeps a page’s own message back, and leaves the box to the person', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    await act(async () => {
      insertIntoComposer('Start the tour', { submit: true })
      insertIntoComposer('A picked element', { focus: false })
    })
    expect(panels()).toHaveLength(0)
    expect(appended).not.toHaveBeenCalled()
    expect(field().textContent).toContain('half a thought')
    expect(field().textContent).toContain('A picked element')
    expect(field().textContent).not.toContain('Start the tour')
  })

  it('meets the guard one by one: a second one waits too', async () => {
    await show()
    await arrives(ask(), ask({ questionId: 'q2', askedAt: 2 }))
    expect(panels()).toHaveLength(1)
    await type('a fi')
    await strike('g')
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    expect(panels()).toHaveLength(0)
    expect(field().textContent).toContain('a fi')
    await pause(1500)
    expect(panels()).toHaveLength(1)
  })

  it('that follows an answer comes at once', async () => {
    await show()
    await arrives(
      ask(),
      ask({ questionId: 'q2', askedAt: 2, questions: [place] }),
    )
    await type('a fig')
    await strike('g')
    await click('Submit answer')
    await settled()
    expect(panels()[0].textContent).toContain('Where?')
  })

  it('waits while a file is being picked for the message', async () => {
    await show()
    await strike('t')
    const input = document.querySelector('footer input[type=file]') as Element
    await act(async () => {
      input.dispatchEvent(new MouseEvent('click', { bubbles: true }))
      field().dispatchEvent(new FocusEvent('focusout', { bubbles: true }))
    })
    await arrives(ask())
    await pause(5000)
    expect(panels()).toHaveLength(0)
    expect(input.isConnected).toBe(true)
    await act(async () => {
      input.dispatchEvent(new Event('cancel', { bubbles: true }))
    })
    await pause(1500)
    await pause(1500)
    expect(panels()).toHaveLength(1)
  })

  it('that closes under the person’s hands does not send their message', async () => {
    await show()
    await arrives(ask())
    await type('a fi')
    await strike('g')
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    expect(field().textContent).toContain('half a thought')
    expect(footer()).toContain('What you typed is with your message.')
    await enter()
    await pause(600)
    await strike('g')
    await pause(900)
    await enter()
    expect(appended).not.toHaveBeenCalled()
    expect(state.draft).toBe('half a thought\n\na fi')
    await pause(1500)
    await pause(1500)
    await enter()
    expect(appended).toHaveBeenCalledTimes(1)
    expect(footer()).not.toContain('What you typed is with your message.')
  })

  it('comes at once when they leave the box', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    await act(async () => {
      field().dispatchEvent(new FocusEvent('focusout', { bubbles: true }))
    })
    expect(panels()).toHaveLength(1)
  })

  /** A button beside the box, and one under a reply. */
  const beside = () =>
    document.querySelector<HTMLElement>(
      '.composer-shell button:not(:disabled)',
    ) as HTMLElement
  const chatElement = () =>
    document.querySelector('[data-chat-session-id]') as HTMLElement
  /** The focus leaves the box for `to`, and React draws before it is there. */
  const goesTo = async (to: HTMLElement) => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
    field().focus()
    const nowhere = vi
      .spyOn(document, 'activeElement', 'get')
      .mockReturnValue(document.body)
    field().dispatchEvent(
      new FocusEvent('focusout', { bubbles: true, relatedTarget: to }),
    )
    // No timer runs in here, and React has drawn what it wants to draw.
    for (let i = 0; i < 20; i++) await Promise.resolve()
    nowhere.mockRestore()
    if (to.isConnected) to.focus()
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    await settled()
    await settled()
  }

  it('takes the caret when they were on the way to a button beside the box', async () => {
    state.draft = ''
    await show()
    await strike('t')
    await arrives(ask())
    const button = beside()
    await goesTo(button)
    expect(panels()).toHaveLength(1)
    expect(button.isConnected).toBe(false)
    expect(document.activeElement).toBe(field())
    // The empty answer box sends nothing.
    await enter()
    expect(isOpen('q1')).toBe(true)
    expect(answer).not.toHaveBeenCalled()
  })

  it('leaves the focus on a button that stays', async () => {
    await show()
    const reply = chatElement().appendChild(document.createElement('footer'))
    const copy = reply.appendChild(document.createElement('button'))
    await strike('t')
    await arrives(ask())
    await goesTo(copy)
    expect(panels()).toHaveLength(1)
    expect(document.activeElement).toBe(copy)
    reply.remove()
  })

  it('has the composer in focus when its own box is locked', async () => {
    await show()
    await strike('t')
    await arrives(ask({ questions: [{ ...place, freeText: false }] }))
    await goesTo(beside())
    expect(panels()).toHaveLength(1)
    const shell = document.querySelector('.composer-shell')
    expect(document.activeElement).toBe(shell)
    expect(shell?.getAttribute('aria-label')).toBe('Choose an option above')
    // The message's own box is another one, and called what it always was.
    settle('q1', { phase: 'closed' })
    await rings()
    await settled()
    expect(panels()).toHaveLength(0)
    expect(shell?.isConnected).toBe(false)
    expect(
      document.querySelector('.composer-shell')?.hasAttribute('aria-label'),
    ).toBe(false)
  })

  it('takes no focus from a button that stays when nobody types', async () => {
    await show()
    const reply = chatElement().appendChild(document.createElement('footer'))
    const copy = reply.appendChild(document.createElement('button'))
    copy.focus()
    await arrives(ask())
    expect(panels()).toHaveLength(1)
    expect(document.activeElement).toBe(copy)
    reply.remove()
  })

  it('waits on when the button opens the file dialog', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    const files = document.querySelector<HTMLElement>(
      '.composer-shell input[type=file]',
    ) as HTMLElement
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
    field().focus()
    beside().focus()
    files.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    await settled()
    expect(panels()).toHaveLength(0)
  })

  it('goes on waiting when they are back in the box at once', async () => {
    await show()
    await strike('t')
    await arrives(ask())
    await act(async () => {
      field().focus()
      beside().focus()
      field().focus()
    })
    await settled()
    expect(panels()).toHaveLength(0)
  })

  it('waits for a character still being composed', async () => {
    await show()
    await strike('t')
    const compose = (name: string) =>
      act(async () => {
        field().dispatchEvent(new CompositionEvent(name, { bubbles: true }))
      })
    await compose('compositionstart')
    await arrives(ask())
    await pause(1700)
    expect(panels()).toHaveLength(0)
    await compose('compositionend')
    await pause(1600)
    expect(panels()).toHaveLength(1)
  })
})
