// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import type { Message, UserMessage } from '@/types/chat'
import { MessageList } from '../MessageList'
import { foldedSummary } from './SentByChatMessage'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: () => new Promise(() => {}),
}))
const copied = vi.hoisted(() => vi.fn(async (_text: string) => true))
vi.mock('@/lib/clipboard', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  copyTextToClipboard: copied,
}))
const panels = vi.hoisted(() => ({
  pages: [] as { id: string }[],
  open: vi.fn(),
}))
vi.mock('@/lib/ui-slots', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useExtPages: () => panels.pages,
}))
vi.mock('@/lib/panel-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  requestPanelOpen: panels.open,
}))

const TEXT = '\nTests are green\n\nThe branch is ready for you.'
const messages: Message[] = [
  { id: 'mine', role: 'user', content: 'Watch the login work', createdAt: 1 },
  {
    id: 'theirs',
    role: 'user',
    content: TEXT,
    sender: { kind: 'session', sessionId: 's_login', title: 'Login' },
    createdAt: 2,
  },
]

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  panels.pages = []
  Element.prototype.scrollTo ??= () => {}
  publishLiveMentionViews(
    'session',
    chatMentionViews([{ id: 's_login', title: 'Fix login bug' }]),
  )
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  publishLiveMentionViews('session', new Map())
  vi.unstubAllGlobals()
})

const render = (
  props: Partial<React.ComponentProps<typeof MessageList>> = {},
) =>
  act(async () =>
    root.render(
      <MessageList messages={messages} sessionId="here" {...props} />,
    ),
  )
const row = () =>
  container.querySelector<HTMLElement>('[data-message-role="sent-by-chat"]')
const toggle = () =>
  row()?.querySelector<HTMLButtonElement>('button[aria-expanded]')
const body = () => row()?.querySelector<HTMLElement>('[data-message-fold]')

describe('a message another chat sent', () => {
  it('is one line that names the chat; the own message stays a bubble', async () => {
    await render()
    expect(row()?.querySelector('[data-chat-name]')?.textContent).toBe(
      'Fix login bug',
    )
    expect(row()?.querySelector('[data-chat-name]')?.className).toContain(
      'text-muted-foreground',
    )
    expect(toggle()?.textContent).toBe('Tests are green')
    expect(toggle()?.getAttribute('aria-expanded')).toBe('false')
    // Hidden, but still there for find in page.
    expect(body()?.getAttribute('hidden')).toBe('until-found')
    expect(body()?.textContent).toContain('The branch is ready for you.')
    expect(container.querySelectorAll('.chat-user-bubble')).toHaveLength(1)
  })

  it('opens in place and folds again', async () => {
    await render()
    await act(async () => toggle()?.click())
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
    expect(body()?.hasAttribute('hidden')).toBe(false)
    await act(async () => toggle()?.click())
    expect(body()?.getAttribute('hidden')).toBe('until-found')
  })

  it('holds its place as it opens: the list stops following its end', async () => {
    // jsdom has no layout: the open message leaves 300 px below the fold.
    let below = 0
    const size = (name: string, value: () => number) =>
      vi
        .spyOn(HTMLElement.prototype, name as 'offsetHeight', 'get')
        .mockImplementation(value)
    const spies = [size('offsetHeight', () => 40)]
    for (const [name, value] of [
      ['clientHeight', () => 500],
      ['scrollHeight', () => 500 + below],
    ] as const) {
      const spy = vi.spyOn(Element.prototype, name, 'get')
      spy.mockImplementation(value)
      spies.push(spy)
    }
    const frame = () =>
      act(
        () => new Promise<void>((done) => requestAnimationFrame(() => done())),
      )
    const following = () =>
      container.querySelector('[aria-label="jump to latest message"]') === null

    await render()
    expect(following()).toBe(true)
    below = 300
    await act(async () => toggle()?.click())
    await frame()
    expect(following()).toBe(false)

    // Folded again there is nothing below: it follows once more.
    below = 0
    await act(async () => toggle()?.click())
    await frame()
    expect(following()).toBe(true)
    for (const spy of spies) spy.mockRestore()
  })

  it('stays open when its row leaves the list and comes back', async () => {
    await render()
    await act(async () => toggle()?.click())
    await render({ messages: messages.slice(0, 1) })
    expect(row()).toBeNull()
    await render()
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
  })

  it('opens for a jump, and for a hit of find in page', async () => {
    await render({ focusMessageId: 'theirs' })
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
    // A jump nobody takes back must not hold it open.
    await act(async () => toggle()?.click())
    expect(toggle()?.getAttribute('aria-expanded')).toBe('false')
    await act(async () => toggle()?.click())
    await render({ focusMessageId: null })
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
    await act(async () => toggle()?.click())
    await act(async () => body()?.dispatchEvent(new Event('beforematch')))
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
  })

  it('answers the commands for the focused message, folded too', async () => {
    await render()
    const action = (name: string) =>
      row()?.querySelector<HTMLButtonElement>(`[data-message-action="${name}"]`)
    // Nothing behind the arrow: Copy shows once it is open.
    expect(action('copy')?.closest('[hidden]')).not.toBeNull()
    await act(async () => action('copy')?.click())
    expect(copied).toHaveBeenCalledExactlyOnceWith(TEXT)
    await act(async () => action('toggle')?.click())
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true')
    expect(action('copy')?.closest('[hidden]')).toBeNull()
  })

  it('keeps a file at its place in the sentence, on the row and open', async () => {
    const file = (id: string, name: string, offset?: number) => ({
      id,
      name,
      size: 1,
      type: 'text/plain',
      ...(offset === undefined ? {} : { offset }),
    })
    await render({
      messages: [
        {
          id: 'theirs',
          role: 'user',
          content: 'Compare  with ',
          sender: { kind: 'session', sessionId: 's_login' },
          attachments: [
            file('a', 'before.txt', 8),
            file('b', 'after.txt', 14),
            file('c', 'notes.txt'),
          ],
          createdAt: 1,
        },
      ],
    })
    expect(toggle()?.textContent).toBe('Compare before.txt with after.txt')
    const prose = row()?.querySelector('.chat-prose')
    expect(prose?.textContent).toContain('before.txt')
    expect(prose?.textContent).toContain('after.txt')
    // One without a place stands above, as in a person's own message.
    expect(prose?.textContent).not.toContain('notes.txt')
    expect(row()?.textContent).toContain('notes.txt')
  })

  it('says so when the chat wrote to itself, without a link to itself', async () => {
    await render({ sessionId: 's_login' })
    expect(toggle()?.textContent).toContain('This chat wrote to itself')
    expect(row()?.querySelector('[data-chat-name]')).toBeNull()
  })

  it('keeps a heading while folded, for a reader that moves by headings', async () => {
    await render()
    expect(row()?.querySelector('h3')?.textContent).toBe(
      'From the chat “Fix login bug”',
    )
  })

  it('says that it is from a chat, whatever the chat is called', async () => {
    publishLiveMentionViews(
      'session',
      chatMentionViews([{ id: 's_login', title: 'iii' }]),
    )
    await render()
    const heading = 'From the chat “iii”'
    expect(row()?.querySelector('h3')?.textContent).toBe(heading)
    const name = row()?.querySelector('[data-chat-name]')
    expect(name?.textContent).toBe('iii')
    expect(name?.getAttribute('aria-label')).toBe('Open chat iii')
    // On the row, and in full under the pointer.
    expect(name?.closest('.truncate.flex')?.textContent).toBe('Chat “iii”')
    expect(row()?.querySelector(`[title="${heading}"]`)).not.toBeNull()
  })

  it('claims no more than the sender says where iii has no proof', async () => {
    const theirs = messages[1] as UserMessage
    const sender = {
      kind: 'session',
      sessionId: 's_login',
      unverified: true,
    } as const
    await render({ messages: [{ ...theirs, sender }] })
    expect(row()?.querySelector('h3')?.textContent).toBe(
      'Says it is from the chat “Fix login bug”',
    )
    expect(
      row()?.querySelector('[title^="Says it is from"]')?.textContent,
    ).toContain('Says it is from chat “')
  })

  it('claims no more where the title is gone either', async () => {
    const theirs = messages[1] as UserMessage
    const sender = {
      kind: 'session',
      sessionId: 's_unknown',
      unverified: true,
    } as const
    await render({ messages: [{ ...theirs, sender }] })
    expect(row()?.textContent).toContain('Says it is from another chat')
  })

  it('sums up the words, not a block a worker draws', () => {
    const message = messages[1] as UserMessage
    const block = '<workflow_input>{"a":1}</workflow_input>'
    const only = { ...message, content: block }
    expect(
      foldedSummary({ ...message, content: `${block}\nGo on` }, '\nGo on'),
    ).toBe('Go on')
    expect(foldedSummary(only, '')).toBe('Data from a worker')
    expect(foldedSummary({ ...message, content: '' })).toBe('')
  })

  it('names the files of a message without words, and works without a title', async () => {
    await render({
      messages: [
        {
          id: 'theirs',
          role: 'user',
          content: '',
          attachments: [
            { id: 'a', name: 'report.pdf', size: 1, type: 'application/pdf' },
          ],
          sender: { kind: 'session', sessionId: 's_unread' },
          createdAt: 2,
        },
      ],
    })
    expect(toggle()?.textContent).toBe('report.pdf')
    expect(row()?.querySelector('h3')?.textContent).toBe('From another chat')
  })
})

// Prevents: what something else sent, standing in the chat as the person's own.
it('names no one when the console cannot read who sent it', async () => {
  const message: Message = {
    id: 'theirs',
    role: 'user',
    content: TEXT,
    sender: { kind: 'unknown' },
    createdAt: 2,
  }
  await render({ messages: [messages[0] as Message, message] })
  const own = container.querySelector<HTMLElement>(
    '[data-message-role="sent-by-unknown"]',
  )
  expect(own?.querySelector('h3')?.textContent).toBe('From an unknown sender')
  expect(own?.querySelector('button[aria-expanded]')?.textContent).toContain(
    'Unknown sender',
  )
})

describe('a message a worker sent by itself', () => {
  const from = (sender: UserMessage['sender']): Message[] => [
    messages[0] as Message,
    { id: 'theirs', role: 'user', content: TEXT, sender, createdAt: 2 },
  ]
  const own = () =>
    container.querySelector<HTMLElement>('[data-message-role="sent-by-worker"]')

  it('is one line under the name of the schedule, and opens', async () => {
    await render({
      messages: from({
        kind: 'schedule',
        worker: 'cron',
        name: 'Morning check',
        id: 's1',
      }),
    })
    const button = own()?.querySelector<HTMLButtonElement>(
      'button[aria-expanded]',
    )
    // The name, not the prompt: that is the same each time.
    expect(button?.textContent).toBe('ScheduleMorning check')
    expect(own()?.querySelector('h3')?.textContent).toBe(
      'From the schedule Morning check',
    )
    expect(row()).toBeNull()
    await act(async () => button?.click())
    expect(button?.getAttribute('aria-expanded')).toBe('true')
    expect(own()?.textContent).toContain('The branch is ready for you.')
  })

  it('leads to the schedule once it is open', async () => {
    const schedule = {
      kind: 'schedule',
      worker: 'cron',
      name: 'Morning check',
      id: 's1',
    } as const
    const link = () =>
      own()?.querySelector<HTMLButtonElement>('[aria-label^="Open schedule"]')
    panels.pages = [{ id: 'cron' }]
    await render({ messages: from(schedule) })
    expect(link()?.closest('[hidden]')).not.toBeNull()
    await act(async () =>
      own()?.querySelector<HTMLElement>('button[aria-expanded]')?.click(),
    )
    expect(link()?.closest('[hidden]')).toBeNull()
    expect(link()?.getAttribute('aria-label')).toBe(
      'Open schedule Morning check',
    )
    await act(async () => link()?.click())
    expect(panels.open).toHaveBeenCalledExactlyOnceWith({
      pageId: 'cron',
      context: { action: 'saved', id: 's1' },
    })

    // Nothing to open: no id, another kind, or no page for schedules.
    await render({ messages: from({ ...schedule, id: undefined }) })
    expect(link()).toBeNull()
    await render({ messages: from({ ...schedule, kind: 'workflow' }) })
    expect(link()).toBeNull()
    panels.pages = []
    await render({ messages: from(schedule) })
    expect(link()).toBeNull()
    expect(own()?.textContent).toContain('Morning check')
  })

  it('names what it can without a name', async () => {
    await render({ messages: from({ kind: 'workflow', worker: 'workflow' }) })
    expect(own()?.querySelector('h3')?.textContent).toBe('From a workflow')
    // Its first line then.
    expect(own()?.querySelector('button[aria-expanded]')?.textContent).toBe(
      'WorkflowTests are green',
    )
    await render({ messages: from({ kind: 'worker', worker: 'slack' }) })
    expect(own()?.querySelector('h3')?.textContent).toBe(
      'From the worker slack',
    )
    expect(own()?.querySelector('button')?.textContent).toContain('slack')
  })

  it("shows the worker's own name on the row, not the one it picked", async () => {
    await render({
      messages: from({ kind: 'worker', worker: 'slack', name: 'Fix login' }),
    })
    const button = own()?.querySelector('button[aria-expanded]')
    expect(button?.textContent).toContain('slack')
    expect(button?.textContent).not.toContain('Fix login')
    expect(own()?.querySelector('h3')?.textContent).toBe(
      'From the worker slack, Fix login',
    )
  })

  it('says under the pointer what the icon alone would say', async () => {
    await render({
      messages: from({ kind: 'schedule', worker: 'cron', name: 'Ada' }),
    })
    expect(own()?.querySelector('[title="From the schedule Ada"]')).not.toBe(
      null,
    )
  })

  it('names the file of a message without a word', async () => {
    const [mine, theirs] = from({ kind: 'schedule', worker: 'cron' })
    await render({
      messages: [
        mine as Message,
        {
          ...(theirs as UserMessage),
          content: '',
          attachments: [
            {
              id: 'f1',
              name: 'report.pdf',
              type: 'application/pdf',
              size: 10,
            },
          ],
        } as Message,
      ],
    })
    expect(
      own()?.querySelector('button[aria-expanded]')?.textContent,
    ).toContain('report.pdf')
  })
})
