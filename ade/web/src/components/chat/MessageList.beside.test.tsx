import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage, Message } from '@/types/chat'

let injected: RegisteredRenderer[] = []
vi.mock('@/lib/ui-slots', async (original) => ({
  ...(await original<typeof import('@/lib/ui-slots')>()),
  useExtRenderers: () => injected,
}))

import { MessageList } from './MessageList'

const call = (id: string, functionId: string): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId,
  description: `call ${id}`,
  input: {},
  output: { ok: true },
  createdAt: 0,
})

/** Several calls, folded to the latest; the first has something to do. */
function folded(display: 'beside' | undefined) {
  injected = [
    {
      path: 'made/page.js',
      workerId: 'w',
      workerName: 'made',
      renderer: {
        id: 'made/page.js#beside',
        isMatch: (id: string) => id === 'made::exec',
        tryRender: () => <div>its output</div>,
        tryRenderDisplay: () => <button type="button">one more thing</button>,
        metadata: { display },
      },
    } as unknown as RegisteredRenderer,
  ]
  const messages: Message[] = [
    {
      id: 'intro',
      role: 'assistant',
      content: 'Working through it.',
      stopReason: 'function_call',
      createdAt: 0,
    },
    call('c1', 'made::exec'),
    call('c2', 'shell::run'),
    call('c3', 'shell::run'),
  ]
  return renderToStaticMarkup(<MessageList messages={messages} />)
}

it('keeps a call in sight in a folded group while something stands beside it', () => {
  const html = folded('beside')
  expect(html).toContain('show all')
  expect(html).toContain('one more thing')
  expect(html).not.toContain('its output')
  expect(folded(undefined)).not.toContain('one more thing')
})
