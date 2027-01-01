// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AskInSideChatContext } from '@/lib/chat-aside'
import type { AssistantMessage, SystemMessage, UserMessage } from '@/types/chat'
import { Message } from './Message'
import { type MessageActions, MessageActionsContext } from './MessageMenu'
import { filesToEdit } from './use-message-actions'

const copied = vi.hoisted(() => vi.fn(async (_text: string) => true))
vi.mock('@/lib/clipboard', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  copyTextToClipboard: copied,
}))

const sent: UserMessage = {
  id: 'u1',
  role: 'user',
  content: 'Give me a plan.',
  createdAt: 1,
}
const reply: AssistantMessage = {
  id: 'a1',
  role: 'assistant',
  content: 'Every hook shares **8 attempts**.',
  createdAt: 2,
}

let container: HTMLDivElement
let root: Root
let phone: boolean

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  phone = true
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: phone && query.includes('max-width'),
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  copied.mockClear()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  vi.useRealTimers()
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const render = (node: ReactNode, actions: MessageActions = {}) =>
  act(async () =>
    root.render(
      <MessageActionsContext.Provider value={actions}>
        <AskInSideChatContext.Provider
          value={{ ask: () => {}, fork: () => {}, quotedIds: new Set() }}
        >
          {node}
        </AskInSideChatContext.Provider>
      </MessageActionsContext.Provider>,
    ),
  )

const items = () =>
  [...document.querySelectorAll<HTMLElement>('[data-message-menu-item]')].map(
    (item) => item.dataset.messageMenuItem,
  )
const choose = (id: string) =>
  act(async () =>
    document
      .querySelector<HTMLElement>(`[data-message-menu-item="${id}"]`)
      ?.click(),
  )
const openMenu = () =>
  act(async () =>
    container
      .querySelector<HTMLElement>('[data-message-action="more"]')
      ?.click(),
  )

/** A finger (or the mouse) goes down on the words, maybe moves, rests, and
 *  lifts, which clicks what is under it. */
async function press(on: Element | null, { type = 'touch', move = 0 } = {}) {
  vi.useFakeTimers()
  const fire = (name: string, clientX: number) => {
    const event = new MouseEvent(name, { bubbles: true, clientX })
    Object.defineProperty(event, 'pointerType', { value: type })
    Object.defineProperty(event, 'isPrimary', { value: true })
    on?.dispatchEvent(event)
  }
  await act(async () => {
    fire('pointerdown', 0)
    if (move) fire('pointermove', move)
    vi.advanceTimersByTime(500)
  })
  await act(async () => {
    fire('pointerup', move)
    fire('click', move)
    vi.advanceTimersByTime(500)
  })
  vi.useRealTimers()
}

describe('a sent message', () => {
  const bubble = () => container.querySelector('.chat-user-bubble p')

  it('opens its actions when a finger rests on it', async () => {
    await render(<Message message={sent} />, { edit: () => {} })
    expect(items()).toEqual([])
    await press(bubble())
    expect(items()).toEqual(['copy', 'select-text', 'edit'])
  })

  it('takes the next tap once the finger, or a pen, has lifted', async () => {
    const edit = vi.fn()
    await render(<Message message={sent} />, { edit })
    await press(bubble(), { type: 'pen' })
    await choose('edit')
    expect(edit).toHaveBeenCalledWith(sent)
  })

  it('leaves a scroll, a tap and the mouse alone', async () => {
    await render(<Message message={sent} />, { edit: () => {} })
    await press(bubble(), { move: 30 })
    await press(bubble(), { type: 'mouse' })
    expect(items()).toEqual([])
  })

  it('goes back to the composer with "Edit and resend"', async () => {
    const edit = vi.fn()
    await render(<Message message={sent} />, { edit })
    await openMenu()
    await choose('edit')
    expect(edit).toHaveBeenCalledWith(sent)
  })

  it('offers no edit where the chat cannot take it back', async () => {
    await render(<Message message={sent} />)
    await openMenu()
    expect(items()).not.toContain('edit')
  })
})

describe('a reply', () => {
  it('has everything in one sheet on a phone', async () => {
    await render(<Message message={reply} copyText={reply.content} />)
    await openMenu()
    expect(items()).toEqual([
      'copy-text',
      'copy-markdown',
      'select-text',
      'side-chat',
      'ask-side-chat',
      'download',
    ])
    await choose('copy-markdown')
    expect(copied).toHaveBeenCalledWith('Every hook shares **8 attempts**.')
  })

  it('keeps only the rare ones in the menu of a wide screen', async () => {
    phone = false
    await render(<Message message={reply} copyText={reply.content} />)
    expect(
      container.querySelector('[data-message-action="side-chat"]'),
    ).not.toBeNull()
    await openMenu()
    expect(items()).toEqual(['ask-side-chat', 'download'])
  })

  it('has no foot for words said on the way, only the actions', async () => {
    await render(
      <Message message={reply} copyText={reply.content} foot="part" />,
    )
    expect(container.querySelector('[data-reply-footer]')).toBeNull()
    expect(
      container.querySelector(
        '[data-reply-part-actions] [data-message-action="copy"]',
      ),
    ).not.toBeNull()
  })
})

describe('a failed turn', () => {
  const failure = (id: string, code: string, text: string): SystemMessage => ({
    id,
    role: 'system',
    kind: 'turn-failure',
    tone: 'error',
    content: text,
    failure: { summary: text, retryable: true },
    technicalDetails: { code, class: 'llm.transient', provider: 'anthropic' },
    createdAt: 1,
  })
  const lost = failure(
    'f1',
    'router/provider_connection',
    'The provider connection was interrupted.',
  )
  const again = () =>
    container.querySelector<HTMLButtonElement>('[data-failure-retry]')

  it('runs again from its own card, and says why when it cannot', async () => {
    const run = vi.fn().mockRejectedValue(new Error('a turn is running'))
    await render(<Message message={lost} />, {
      retry: { failureId: 'f1', run },
    })
    await act(async () => again()?.click())
    expect(run).toHaveBeenCalledTimes(1)
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'a turn is running',
    )
    expect(again()?.disabled).toBe(false)
  })

  it('is offered by the last failure alone', async () => {
    await render(<Message message={lost} />, {
      retry: { failureId: 'f2', run: async () => {} },
    })
    expect(again()).toBeNull()
  })
})

describe('filesToEdit', () => {
  it('gives the draft its own copies, where they stood in the words', async () => {
    const message: UserMessage = {
      ...sent,
      attachments: [
        {
          id: 'chart',
          name: 'chart.png',
          size: 3,
          type: 'image/png',
          dataUrl: 'data:image/png;base64,AAAA',
          offset: 4,
        },
        { id: 's', name: '/skill:qa', size: 0, type: 'text/x-skill' },
      ],
    }
    const { attachments, missing } = await filesToEdit(message, 's1')
    expect(missing).toEqual([])
    expect(attachments).toHaveLength(1)
    expect(attachments[0]).toMatchObject({ name: 'chart.png', offset: 4 })
    expect(attachments[0].id).not.toBe('chart')
    expect(attachments[0].attachmentId).toBeUndefined()
  })

  it('has nothing to read back for words alone', async () => {
    expect(await filesToEdit(sent, 's1')).toEqual({
      attachments: [],
      missing: [],
    })
  })
})
