// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SteeredMessage, SteeredState } from '@/lib/backend/types'
import {
  SteerMark,
  type SteerMarks,
  SteerMarksContext,
  useOncePerRun,
  useSteerMarks,
} from './steer-mark'

let root: Root
let host: HTMLDivElement
let read: (steered: readonly SteeredMessage[]) => void
let lost: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

function Chat({ session }: { session: string }) {
  const [marks, onRead, onLost] = useSteerMarks(session)
  read = onRead
  lost = onLost
  return (
    <TooltipProvider>
      <SteerMarksContext.Provider value={marks}>
        <SteerMark messageId="m1" />
      </SteerMarksContext.Provider>
    </TooltipProvider>
  )
}
const show = (session = 's1') =>
  act(async () => root.render(<Chat session={session} />))
const says = (state: SteeredState, id = 'm1') =>
  act(async () => read([{ id, state }]))
const mark = () => host.querySelector('[data-steer-mark]')

it('says that a message waits to be read, and then that it was', async () => {
  await show()
  expect(mark()).toBeNull()
  await says('waiting')
  expect(mark()?.textContent).toContain('Steer · waiting to be read')
  await says('read')
  expect(mark()?.textContent).toContain('The agent has read it')
  expect(mark()?.getAttribute('role')).toBe('status')
})

it('does not announce a mark that is only shown again', async () => {
  const again = (key: string) =>
    act(async () =>
      root.render(
        <TooltipProvider key={key}>
          <SteerMarksContext.Provider value={new Map([['m1', 'read']])}>
            <SteerMark messageId="m1" />
          </SteerMarksContext.Provider>
        </TooltipProvider>,
      ),
    )
  await again('a')
  await again('b')
  expect(mark()).not.toBeNull()
  expect(mark()?.getAttribute('role')).toBeNull()
})

it('announces nothing when a chat is opened whose messages are read', async () => {
  await show()
  await says('read')
  expect(mark()?.getAttribute('role')).toBeNull()
})

it('keeps what is known when nobody can tell any more, and waits for nothing', async () => {
  await show()
  await says('read')
  await act(async () => lost())
  expect(mark()).not.toBeNull()
  await says('waiting')
  await act(async () => lost())
  expect(mark()).toBeNull()
})

it('says when nobody confirmed it', async () => {
  await show()
  await says('unconfirmed')
  expect(mark()?.textContent).toContain('Steer · may not have arrived')
})

it('shows nothing on any other message, nor in another chat', async () => {
  await show()
  await says('waiting', 'm2')
  expect(mark()).toBeNull()
  await says('waiting')
  await show('s2')
  expect(mark()).toBeNull()
})

it('says it once for messages that follow each other', async () => {
  const user = (id: string) => ({ id, role: 'user' as const })
  const answer = { id: 'a', role: 'assistant' as const }
  const marks = new Map<string, SteeredState>([
    ['1', 'read'],
    ['2', 'read'],
    ['3', 'unconfirmed'],
    ['5', 'read'],
  ])
  const seen: SteerMarks[] = []
  const Marks = ({ messages }: { messages: ReturnType<typeof user>[] }) => {
    seen.push(useOncePerRun(messages, marks))
    return null
  }
  const messages = () =>
    [
      user('0'),
      user('1'),
      user('2'),
      user('3'),
      answer,
      user('4'),
      user('5'),
    ] as ReturnType<typeof user>[]
  await act(async () => root.render(<Marks messages={messages()} />))
  expect([...seen[0].keys()]).toEqual(['1', '3', '5'])
  // An answer that streams in draws no message again.
  await act(async () => root.render(<Marks messages={messages()} />))
  expect(seen[1]).toBe(seen[0])
})
