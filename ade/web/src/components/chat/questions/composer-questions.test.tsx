// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'

/** A stored question takes the composer, and the unsent message survives it. */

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
  arrives,
  ask,
  button,
  click,
  enter,
  field,
  panels,
  passOn,
  place,
  reload,
  rings,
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

describe('a question in the composer', () => {
  it('sets the unsent message aside and brings it back after the answer', async () => {
    await show()
    expect(field().textContent).toBe('half a thought')
    await arrives(ask())
    expect(panels()[0].textContent).toContain('Which tree?')
    expect(panels()[0].textContent).toContain('Your unsent message is kept')
    expect(field().textContent).toBe('')
    await enter()
    expect(answer).not.toHaveBeenCalled()

    await type('a fig')
    expect(state.draft).toBe('half a thought')
    await enter()
    expect(sent()).toEqual([[{ header: 'Tree', other: 'a fig' }]])
    expect(panels()).toHaveLength(0)
    expect(field().textContent).toBe('half a thought')
    expect(state.draft).toBe('half a thought')
  })

  it('moves on with a pick, and the last one sends', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    await click('Pear')
    await advanced()
    expect(answer).not.toHaveBeenCalled()
    expect(panels()[0].textContent).toContain('Where?')
    await click('Previous question')
    expect(button('Pear').getAttribute('aria-pressed')).toBe('true')
    await click('Next question')
    await click('Plum')
    await advanced()
    expect(sent()).toEqual([
      [
        { header: 'Tree', choice: 'Pear' },
        { header: 'Place', choice: 'Plum' },
      ],
    ])
    expect(panels()).toHaveLength(0)
  })

  it('waits for words that follow a pick at once', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    await click('Pear')
    await type('n')
    await advanced()
    expect(answer).not.toHaveBeenCalled()
    expect(panels()[0].textContent).toContain('Which tree?')
    expect(button('Pear').getAttribute('aria-pressed')).toBe('false')
    expect(field().textContent).toBe('n')
  })

  it('takes several ticks, and Enter in an empty field submits them', async () => {
    await show()
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    expect(button('Submit answer').disabled).toBe(true)
    await click('Plum')
    await click('Pear')
    await click('Plum')
    await enter()
    expect(sent()).toEqual([[{ header: 'Tree', choices: ['Pear'] }]])
  })

  it('takes the picks back when the person writes an answer', async () => {
    await show()
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    await click('Plum')
    await type('a fig')
    expect(button('Plum').getAttribute('aria-pressed')).toBe('false')
    await click('Submit answer')
    expect(sent()).toEqual([[{ header: 'Tree', other: 'a fig' }]])
  })

  it('puts words a pick replaces into the message at once', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    await type('or maybe a fig')
    await click('Pear')
    expect(state.draft).toBe('half a thought\n\nor maybe a fig')
    expect(field().textContent).toBe('')
    await advanced()
    await click('Plum')
    await advanced()
    expect(sent()[0][0]).toEqual({ header: 'Tree', choice: 'Pear' })
    expect(field().textContent).toContain('or maybe a fig')
  })

  it('keeps both texts through a reload and another chat', async () => {
    await show()
    await arrives(ask({ questions: [tree, place] }))
    await click('Pear')
    await advanced()
    await type('by the ga')
    await reload()
    await show()
    expect(panels()[0].textContent).toContain('Where?')
    expect(field().textContent).toBe('by the ga')
    expect(state.draft).toBe('half a thought')
    await type('by the gate')
    await enter()
    expect(sent()).toEqual([
      [
        { header: 'Tree', choice: 'Pear' },
        { header: 'Place', other: 'by the gate' },
      ],
    ])
    expect(field().textContent).toBe('half a thought')
  })

  it('answered elsewhere, goes and leaves the half-written answer in the message', async () => {
    await show()
    await arrives(ask())
    await type('a fi')
    settle('q1', {
      answers: [{ header: 'Tree', choice: 'Plum' }],
      outcome: 'answered',
    })
    await rings()
    expect(panels()).toHaveLength(0)
    expect(state.draft).toBe('half a thought\n\na fi')
    expect(field().textContent).toContain('half a thought')
    expect(answer).not.toHaveBeenCalled()
  })

  it('answered elsewhere while the chat was closed, still gives the words back', async () => {
    await show()
    await arrives(ask())
    await type('a fi')
    await reload()
    settle('q1', { outcome: 'withdrawn' })
    await show()
    expect(panels()).toHaveLength(0)
    expect(state.draft).toBe('half a thought\n\na fi')
  })

  it('comes only once its parent agent has passed it on', async () => {
    await show()
    await arrives(ask({ waitsOnAgent: true }))
    expect(panels()).toHaveLength(0)
    expect(field().textContent).toBe('half a thought')
    passOn('q1')
    await rings()
    expect(panels()).toHaveLength(1)
  })

  it('keeps the keyboard here from question to question, and takes it from nowhere else', async () => {
    await show()
    const elsewhere = document.body.appendChild(document.createElement('input'))
    elsewhere.focus()
    await arrives(ask({ questions: [tree, place, tree] }))
    expect(document.activeElement).toBe(elsewhere)
    await type('a fig')
    button('Next question').focus()
    await click('Next question')
    await settled()
    expect(document.activeElement).toBe(field())
  })
})
