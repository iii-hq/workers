// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { registerExtReplyAction } from '@/lib/ui-slots'
import type { ReplyActionProps } from '@/types/injectable-ui'
import { Message } from './Message'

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
  vi.unstubAllGlobals()
})

const register = (
  id: string,
  render: (props: ReplyActionProps) => React.ReactNode,
  order?: number,
) => {
  offs.push(
    registerExtReplyAction({ id, order, scope: 'w', path: 'w/page.js', render }),
  )
}
const onReveal = vi.fn()
const reply = (id: string, content: string, streaming = false) => (
  <Message
    message={{ id, role: 'assistant', content, streaming, createdAt: 1 }}
    sessionId="s1"
    onReveal={onReveal}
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
    host.querySelectorAll('[data-reply-actions] button'),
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
  expect(onReveal).toHaveBeenCalledWith('e1:2')
  show(drawn())
  expect(element()?.textContent?.trim()).toBe('Hello you')
})
