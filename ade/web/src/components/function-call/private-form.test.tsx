// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { registerExtRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import { useFunctionCallRenderers } from './renderer-registry'

it('uses the console card for private forms in chats and traces', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const render = vi.fn(() => <p>Another card</p>)
  const unregister = registerExtRenderer({
    scope: 'example',
    path: 'example/page.js',
    renderer: {
      id: 'example/page.js#card',
      isMatch: () => true,
      tryRender: render,
      tryRenderPreview: render,
      tryRenderDisplay: render,
    },
  })
  const message: FunctionCallMessage = {
    id: 'a',
    role: 'function-call',
    functionId: 'secrets::form::ask',
    createdAt: 1,
    input: {},
    output: {
      status: 'awaiting_answer',
      question_id: 'f',
      session_id: 's',
      form: { v: 1, form_id: 'f' },
    },
  }
  const pane = document.createElement('div')
  const root = createRoot(pane)
  function Surface() {
    const renderers = useFunctionCallRenderers()
    const matches = renderers.filter((r) => r.isMatch(message.functionId))
    const other = renderers.find((r) => r.isMatch('example::ask'))
    return (
      <>
        {matches.map((r) => (
          <p key={r.id}>
            {r.tryRender(message) && r.tryRenderDisplay?.(message) && r.id}
          </p>
        ))}
        <p>{other?.id}</p>
      </>
    )
  }
  try {
    await act(async () => root.render(<Surface />))
    expect(pane.textContent).toBe(
      'first-party/private-formexample/page.js#card',
    )
    expect(render).not.toHaveBeenCalled()
  } finally {
    act(() => root.unmount())
    unregister()
    vi.unstubAllGlobals()
  }
})
