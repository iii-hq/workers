// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { SideChatRepliesContext } from '@/lib/chat-aside'
import { getChatMessageFocus, resetTraceLinksForTests } from '@/lib/trace-links'
import { registerExtReplyAction } from '@/lib/ui-slots'
import type { ReplyActionProps } from '@/types/injectable-ui'
import { Message } from './Message'
import { MessageList } from './MessageList'

let host: HTMLDivElement
let root: Root
let offs: (() => void)[] = []

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  for (const off of offs) off()
  offs = []
  resetTraceLinksForTests()
  vi.unstubAllGlobals()
})

const register = (
  id: string,
  render: (props: ReplyActionProps) => React.ReactNode,
  order?: number,
) => {
  offs.push(
    registerExtReplyAction({
      id,
      order,
      scope: 'w',
      path: 'w/page.js',
      render,
    }),
  )
}
const reply = (id: string, content: string, streaming = false) => (
  <Message
    message={{ id, role: 'assistant', content, streaming, createdAt: 1 }}
    sessionId="s1"
  />
)
const show = (node: React.ReactNode) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <div data-chat-session-id="s1">{node}</div>
      </TooltipProvider>,
    ),
  )
const buttons = () =>
  Array.from(
    host.querySelectorAll(
      '[data-reply-footer] button:not([data-message-action="more"])',
    ),
    (button) => button.getAttribute('aria-label') ?? button.textContent,
  )

it('stands after Copy, in its order, and only under a finished text', () => {
  register('w-late', () => <button type="button">Late</button>, 200)
  register('w-old', () => <button type="button">Old</button>)
  register('w-old', () => <button type="button">Read</button>)
  register('w-off', () => null)
  show(reply('e1:0', 'Hello', true))
  expect(buttons()).toEqual([])
  show(reply('e1:0', 'Hello'))
  expect(buttons()).toEqual(['Copy reply', 'Read', 'Late'])
})

it('gets the text, where it is drawn, and a way to it, also after it is gone', () => {
  let got: ReplyActionProps | undefined
  register('w-read', (props) => {
    got = props
    return null
  })
  const drawn = () => (
    <>
      {reply('e0:0', 'Another')}
      {reply('e1:2', 'Hello **you**')}
    </>
  )
  show(drawn())
  const { sessionId, messageId, text, element, reveal } =
    got as ReplyActionProps
  expect([sessionId, messageId, text]).toEqual(['s1', 'e1', 'Hello **you**'])
  // Its words alone: no name above, no buttons below.
  expect(element()?.textContent?.trim()).toBe('Hello you')
  // Scrolled away, and back as another element.
  show(null)
  expect(element()).toBeNull()
  reveal()
  expect(getChatMessageFocus()).toMatchObject({
    sessionId: 's1',
    entryId: 'e1',
    text: { id: 'e1:2', content: 'Hello **you**' },
  })
  show(drawn())
  expect(element()?.textContent?.trim()).toBe('Hello you')
})

it('tells two texts of one entry apart, also when only one is on the page', () => {
  const got = new Map<string, ReplyActionProps>()
  register('w-read', (props) => {
    got.set(props.text, props)
    return null
  })
  const text = (which: string) => got.get(which)?.element()?.textContent?.trim()
  show([
    <div key="1">{reply('e1:1', 'One')}</div>,
    <div key="2">{reply('e1:3', 'Two')}</div>,
  ])
  expect(got.get('One')?.messageId).toBe(got.get('Two')?.messageId)
  expect(got.get('One')?.textId).not.toBe(got.get('Two')?.textId)
  expect([text('One'), text('Two')]).toEqual(['One', 'Two'])
  // The far one of a long chat isn't drawn: none, rather than the other text.
  show(reply('e1:3', 'Two'))
  expect(text('One')).toBeUndefined()
  expect(text('Two')).toBe('Two')
  // Read again without the thought before them: One has Two's old number.
  const [one, two] = [got.get('One'), got.get('Two')]
  show([
    <div key="1">{reply('e1:2', 'Zero')}</div>,
    <div key="2">{reply('e1:3', 'One')}</div>,
    <div key="3">{reply('e1:4', 'Two')}</div>,
  ])
  expect(one?.element()?.textContent?.trim()).toBe('One')
  expect(two?.element()?.textContent?.trim()).toBe('Two')
})

it("stands on a side chat's summary too", () => {
  register('w-read', () => <button type="button">Read</button>)
  show(
    <SideChatRepliesContext
      value={{
        summaries: new Set(['e1']),
        bringBackLabel: 'Bring back',
        bringBack: () => {},
      }}
    >
      {reply('e1:0', 'In short.')}
    </SideChatRepliesContext>,
  )
  expect(host.querySelector('[data-side-chat-summary]')?.textContent).toContain(
    'Read',
  )
  expect(host.querySelector('[data-reply-prose]')?.textContent?.trim()).toBe(
    'In short.',
  )
})

it('stands under a text between two rounds of calls too', () => {
  register('w-read', ({ text }) => <button type="button">{text}</button>)
  const call = (id: string) =>
    ({
      id,
      role: 'function-call',
      functionCallId: id,
      functionId: 'shell::exec',
      input: {},
      output: 'ok',
      createdAt: 1,
      durationMs: 1,
    }) as const
  const text = (id: string, content: string) =>
    ({ id, role: 'assistant', content, createdAt: 1 }) as const
  show(
    <MessageList
      sessionId="s1"
      messages={[
        text('e1:0', 'First'),
        call('c1'),
        call('c2'),
        text('e2:0', 'Between'),
        call('c3'),
        call('c4'),
        text('e3:0', 'Last'),
      ]}
    />,
  )
  expect(buttons().filter((name) => name !== 'Copy reply')).toEqual([
    'First',
    'Between',
    'Last',
  ])
})
