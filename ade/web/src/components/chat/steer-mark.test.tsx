// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SteeredState } from '@/lib/backend/types'
import { SteerMark, SteerMarksContext, useSteerMarks } from './steer-mark'

type Rows = { id: string; state: SteeredState }[]

let root: Root
let host: HTMLDivElement
let rows: Rows
let ring: (() => void) | undefined
const listSteered = vi.fn(async (_session: string): Promise<Rows> => rows)
const off = vi.fn()
const onQueuedMessage = vi.fn((_session: string, onEvent: () => void) => {
  ring = onEvent
  return off
})

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  rows = []
  vi.clearAllMocks()
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

function Chat({ session, foreign, running }: Shown) {
  const marks = useSteerMarks({
    sessionId: session,
    enabled: foreign,
    running,
    listSteered,
    onQueuedMessage,
  })
  return (
    <TooltipProvider>
      <SteerMarksContext.Provider value={marks}>
        <SteerMark messageId="m1" />
      </SteerMarksContext.Provider>
    </TooltipProvider>
  )
}
type Shown = { session: string; foreign: boolean; running: boolean }
const show = (shown: Partial<Shown> = {}) =>
  act(async () =>
    root.render(<Chat session="s1" foreign running={true} {...shown} />),
  )

it('says that a message waits to be read, and then that it was', async () => {
  rows = [{ id: 'm1', state: 'waiting' }]
  await show()
  expect(host.textContent).toBe('Steer · waiting to be read')
  rows = [{ id: 'm1', state: 'read' }]
  await act(async () => ring?.())
  expect(host.textContent).toBe('Steer')
})

it('says when a turn ended before the agent confirmed it', async () => {
  rows = [{ id: 'm1', state: 'waiting' }]
  await show()
  rows = [{ id: 'm1', state: 'unconfirmed' }]
  await show({ running: false })
  expect(host.textContent).toBe('Steer · may not have arrived')
})

it('shows nothing under any other message, and asks nothing of iii', async () => {
  rows = [{ id: 'm2', state: 'waiting' }]
  await show()
  expect(host.textContent).toBe('')
  listSteered.mockClear()
  await show({ session: 's2', foreign: false })
  expect(listSteered).not.toHaveBeenCalled()
  expect(off).toHaveBeenCalled()
})

it('takes no late answer of another chat', async () => {
  let answer: (rows: Rows) => void = () => {}
  listSteered.mockImplementationOnce(() => new Promise((r) => (answer = r)))
  await show()
  await show({ session: 's2' })
  await act(async () => answer([{ id: 'm1', state: 'waiting' }]))
  expect(host.textContent).toBe('')
})

it('keeps what it shows when a reading fails', async () => {
  rows = [{ id: 'm1', state: 'waiting' }]
  await show()
  listSteered.mockRejectedValueOnce(new Error('away'))
  await act(async () => ring?.())
  expect(host.textContent).toBe('Steer · waiting to be read')
})
