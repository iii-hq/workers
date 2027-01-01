// @vitest-environment jsdom

/** A picture a call answered with is drawn where its answer is shown. */

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { FunctionCallMessage } from '@/types/chat'
import { FunctionCallCard } from './FunctionCallCard'

const { call } = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: async () => ({ call }),
}))

const read = (path: string, content: unknown[]): FunctionCallMessage => ({
  id: 'm-1',
  role: 'function-call',
  functionId: 'claude-code::Read',
  input: { file_path: path },
  output: { content, details: undefined },
  sessionId: 's-1',
  createdAt: 5_000,
  settledAt: 9_000,
})

let root: Root
let host: HTMLElement
beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  call.mockReset()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

async function response(message: FunctionCallMessage): Promise<HTMLElement> {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <FunctionCallCard message={message} defaultOpen />
      </TooltipProvider>,
    ),
  )
  const pane = host.querySelector<HTMLElement>(
    '[data-function-pane="response"]',
  )
  if (!pane) throw new Error('no response pane')
  return pane
}

describe('a picture in a call’s response', () => {
  it('draws the one of the result in place of its bytes', async () => {
    const pane = await response(
      read('/tmp/a.png', [
        { type: 'image', mime: 'image/png', data: 'QUJD', attachment_id: 'a1' },
      ]),
    )
    expect(pane.querySelector('img')?.src).toBe('data:image/png;base64,QUJD')
    expect(pane.textContent).toBe('Response')
    expect(call).not.toHaveBeenCalled()
  })

  it('keeps the words beside it', async () => {
    const pane = await response(
      read('/tmp/a.png', [
        { type: 'text', text: 'Took a screenshot' },
        { type: 'image', mime: 'image/png', data: 'QUJD' },
      ]),
    )
    expect(pane.querySelector('img')).not.toBeNull()
    expect(pane.querySelector('pre')?.textContent).toBe('Took a screenshot')
    expect(pane.textContent).not.toContain('QUJD')
  })

  it('reads the file of one that came as a word', async () => {
    call.mockResolvedValue({ content: 'QUJD', size: 3, length: 3, mtime: 8 })
    const pane = await response(
      read('/tmp/old.png', [{ type: 'text', text: '[image]' }]),
    )
    expect(pane.querySelector('img')?.alt).toBe('old.png')
    expect(pane.textContent).toBe('Response')
  })

  it('says so when the file changed after the call', async () => {
    call.mockResolvedValue({ content: 'QUJD', size: 3, length: 3, mtime: 10 })
    const pane = await response(
      read('/tmp/changed.png', [{ type: 'text', text: '[image]' }]),
    )
    expect(pane.querySelector('img')).toBeNull()
    expect(pane.textContent).toContain('the file changed since')
    expect(pane.textContent).toContain('[image]')
  })
})
