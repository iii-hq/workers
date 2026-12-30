// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'

/** The approve, deny and always commands answer the card last used. */

const mocks = vi.hoisted(() => ({ answered: [] as string[] }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => <div data-message-list="" />,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const noop = () => {}
let root: Root
let host: HTMLDivElement
let commands: PageCommand[]
const register: PageCommandsApi['register'] = (rows) => {
  commands.push(...rows)
  return () => {
    commands = commands.filter((command) => !rows.includes(command))
  }
}

const command = (id: string) => {
  const found = commands.find((entry) => entry.id === id)
  if (!found) throw new Error(`no ${id} command`)
  return found
}
/** Runs it as the palette does: only when it is offered. */
const run = (id: string) => {
  const offered = command(id).enabled?.() ?? true
  if (offered) command(id).run()
  return offered
}

/** Draws rows as the message list does: plain, or in a group of calls. */
const draw = (html: string) => {
  const list = host.querySelector('[data-message-list]')
  if (!list) throw new Error('no message list')
  list.innerHTML = html
  for (const button of list.querySelectorAll('[data-message-action]')) {
    const row = button.closest<HTMLElement>('[data-message-row]')
    button.addEventListener('click', () => {
      mocks.answered.push(`${button.textContent} ${row?.dataset.messageRow}`)
      row?.querySelector('[data-approval-actions]')?.remove()
    })
  }
}
const waiting = (id: string) =>
  `<div data-message-row="${id}" tabindex="-1"><p>${id}</p><div data-approval-actions><button data-message-action="approve">approve</button><button data-message-action="deny">deny</button></div></div>`
const plain = (id: string) =>
  `<div data-message-row="${id}" tabindex="-1"><p>${id}</p></div>`
const at = (selector: string) => {
  const node = host.querySelector<HTMLElement>(selector)
  if (!node) throw new Error(`no ${selector}`)
  return node
}
const button = (id: string, action = 'approve') =>
  at(`[data-message-row="${id}"] [data-message-action="${action}"]`)
const press = (node: HTMLElement) =>
  node.dispatchEvent(new Event('pointerdown', { bubbles: true }))

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.answered = []
  commands = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{
            id: 's-1',
            title: 'Chat',
            model: MODEL,
            started: true,
            hydrated: true,
            status: 'idle',
            messages: [
              { id: 'u', role: 'user', content: 'Hello', createdAt: 1 },
            ],
            createdAt: 1,
            updatedAt: 2,
          }}
          backend={{ id: 'mock' } as unknown as ChatBackend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          commands={{ register } as PageCommandsApi}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

describe('the approve command', () => {
  it.each([
    ['clicked', () => press(button('a'))],
    ['focused', () => button('a').focus()],
  ])(
    'leaves the other call alone when the card %s last is answered',
    (_, use) => {
      draw(waiting('a') + waiting('b'))
      use()
      button('a').click()
      // The focus moves on, to the message box or the palette.
      at('[contenteditable="true"]').focus()
      expect(run('approve')).toBe(false)
      expect(run('deny')).toBe(false)
      // The card left the page: the other one was still not looked at.
      draw(waiting('b'))
      expect(run('approve')).toBe(false)
      expect(mocks.answered).toEqual(['approve a'])
    },
  )

  it('answers the card used last while it waits', () => {
    draw(waiting('a') + waiting('b'))
    press(button('a'))
    at('[data-message-row="b"]').focus()
    at('[contenteditable="true"]').focus()
    expect(run('deny')).toBe(true)
    expect(mocks.answered).toEqual(['deny b'])
  })

  it('answers the only waiting call when no row was used', () => {
    draw(plain('m') + waiting('a'))
    at('[contenteditable="true"]').focus()
    expect(run('approve')).toBe(true)
    expect(mocks.answered).toEqual(['approve a'])
  })

  it.each([
    ['clicked', () => press(at('[data-message-row="b"] p'))],
    ['focused', () => at('[data-message-row="b"]').focus()],
  ])('answers no other call when the row %s last does not wait', (_, use) => {
    draw(waiting('a') + plain('b'))
    use()
    expect(run('approve')).toBe(false)
    // Neither the one used before it.
    button('a').focus()
    use()
    expect(run('approve')).toBe(false)
    expect(mocks.answered).toEqual([])
  })

  it('is not offered when two calls wait and none was used', () => {
    draw(waiting('a') + waiting('b'))
    expect(run('approve')).toBe(false)
    expect(mocks.answered).toEqual([])
  })

  it('answers the focused call of a group, not its first', () => {
    draw(`<div data-message-row="group">${waiting('a')}${waiting('b')}</div>`)
    button('b', 'deny').focus()
    expect(run('approve')).toBe(true)
    expect(mocks.answered).toEqual(['approve b'])
  })

  it('is not offered for a request without that answer', () => {
    draw(
      '<div data-message-row="a"><div data-approval-actions><button>allow once</button></div></div>',
    )
    expect(run('approve')).toBe(false)
  })
})
