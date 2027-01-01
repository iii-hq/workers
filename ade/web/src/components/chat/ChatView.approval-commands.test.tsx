// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { FunctionCallMessage, Message } from '@/types/chat'
import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'

/** The approve, deny and always commands answer the card last used. */

const mocks = vi.hoisted(() => ({ answered: [] as string[], realList: false }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => {
  const original = await importOriginal<typeof import('./MessageList')>()
  const MessageList: typeof original.MessageList = (props) =>
    mocks.realList ? (
      <original.MessageList {...props} />
    ) : (
      <div data-message-list="" />
    )
  return { ...original, MessageList }
})

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const noop = () => {}
const resolveApproval = vi.fn(async () => {})
const backend = { id: 'mock', resolveApproval } as unknown as ChatBackend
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

const show = (messages: Message[]) =>
  act(async () =>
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
            messages,
            createdAt: 1,
            updatedAt: 2,
          }}
          backend={backend}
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
const said: Message = { id: 'u', role: 'user', content: 'Hello', createdAt: 1 }

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.answered = []
  mocks.realList = false
  resolveApproval.mockClear()
  commands = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await show([said])
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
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
    // The row of a group has the key of its first call.
    draw(`<div data-message-row="a">${waiting('a')}${waiting('b')}</div>`)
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

/** The rows as the message list draws them: every call is in a group. */
describe('the approve command in a group of calls', () => {
  const call = (id: string, pendingApproval: boolean): FunctionCallMessage => ({
    id,
    role: 'function-call',
    functionId: 'notes::add',
    input: {},
    ...(pendingApproval ? { pendingApproval } : { output: 'ok' }),
    functionCallId: `fc-${id}`,
    sessionId: 's-1',
    createdAt: 2,
  })
  const event: Message = {
    id: 'e_obsfired_sub_1_1',
    role: 'system',
    kind: 'observer-fired',
    content: 'a file changed',
    observer: {
      observer_id: 'sub_1',
      target: 'harness::send',
      once: false,
      retired: false,
      fired_at: 1,
    },
    createdAt: 1,
  }
  const inGroup = '[data-message-row] [data-message-row'
  beforeEach(() => {
    mocks.realList = true
    Element.prototype.scrollTo ??= () => {}
    Element.prototype.scrollIntoView ??= () => {}
  })

  it('is off when the row used is the event before the waiting call', async () => {
    await show([said, event, call('b', true)])
    press(at(`${inGroup}="${event.id}"]`))
    expect(command('approve').enabled?.()).toBe(false)
    press(at(`${inGroup}="b"]`))
    expect(command('approve').enabled?.()).toBe(true)
  })

  it('is reached with the next message command, past the first call', async () => {
    await show([said, call('a', false), call('b', true)])
    const row = () =>
      document.activeElement?.getAttribute('data-message-row') ?? null
    const down = () => {
      act(() => command('next-message').run())
      return row()
    }
    // The message, the group, its first call and the waiting one.
    expect([down(), down(), down(), down()]).toEqual(['u', 'fc-a', 'a', 'b'])
    expect(command('approve').enabled?.()).toBe(true)
    // The commands of the focused message act on that call, which has nothing
    // to open, and not on the first.
    const toggles: Element[] = []
    host.addEventListener('click', (event) =>
      toggles.push(event.target as Element),
    )
    act(() => command('expand').run())
    expect(toggles).toEqual([])
  })

  it('answers the request in the bar, and only once it can be read', async () => {
    // Everything is in view: a request scrolled away folds the bar.
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
      ...{ x: 0, y: 0, left: 0, top: 0 },
      ...{ right: 300, bottom: 100, width: 300, height: 100 },
      toJSON: () => null,
    })
    await show([said, call('a', true), call('b', true)])
    // The bar stands on the first; the other one is not what it would answer.
    press(at(`${inGroup}="b"]`))
    expect(command('approve').enabled?.()).toBe(false)
    press(at(`${inGroup}="a"]`))
    await act(async () => command('approve').run())
    expect(resolveApproval).not.toHaveBeenCalled()
    await vi.waitFor(
      async () => {
        await act(async () => command('approve').run())
        expect(resolveApproval).toHaveBeenCalled()
      },
      { timeout: 4000, interval: 100 },
    )
    expect(resolveApproval.mock.calls).toEqual([
      ['s-1', 'fc-a', 'allow', expect.anything()],
    ])
  })

  it.each([
    ['its first call waits', true, false],
    ['its last call waits', false, true],
    ['two calls wait', true, true],
  ])('is off when its header was used and %s', async (_, first, last) => {
    // A batch of three has a header.
    await show([said, call('a', first), call('b', last), call('c', false)])
    press(at('.chat-tool-group__head'))
    expect(command('approve').enabled?.()).toBe(false)
  })
})
