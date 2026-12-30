// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'
import type { StepToMessage } from './use-message-steps'

const call = (id: string): Message => ({
  id,
  role: 'function-call',
  functionId: 'shell::run',
  functionCallId: id,
  input: {},
  output: { ok: true },
  createdAt: 2,
})
const messages: Message[] = [
  { id: 'm1', role: 'user', content: 'Look', createdAt: 1 },
  call('c1'),
  { id: 'm2', role: 'user', content: 'Thanks', createdAt: 3 },
]

let host: HTMLDivElement
let root: Root
const step = createRef<StepToMessage>()

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollTo ??= () => {}
  Element.prototype.scrollIntoView ??= () => {}
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(() =>
    root.render(
      <TooltipProvider>
        <MessageList messages={messages} stepRef={step} defaultOpenCalls />
      </TooltipProvider>,
    ),
  )
})
afterEach(async () => {
  await act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const walk = async (delta: 1 | -1, times: number) => {
  const seen: (string | undefined)[] = []
  for (let i = 0; i < times; i++) {
    await act(() => step.current?.(delta))
    seen.push((document.activeElement as HTMLElement).dataset.messageRow)
  }
  return seen
}

describe('next and previous message by key', () => {
  /* The batch holds its calls: asked for the message after the call, the old
     walk found the batch again and stayed on its first call. */
  it('goes through a batch and out at its other end', async () => {
    const down = await walk(1, 5)
    expect(down[0]).toBe('m1')
    expect(down.at(-1)).toBe('m2')
    const up = await walk(-1, 4)
    expect(up.at(-1)).toBe('m1')
  })

  it('starts at the last message going up', async () => {
    expect(await walk(-1, 1)).toEqual(['m2'])
  })
})
