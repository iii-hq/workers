// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { WelcomeHandoff } from './WelcomeHandoff'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

afterEach(() => {
  document.body.innerHTML = ''
})

/** The composer's foot stands at 300 in the welcome, at 700 after it. */
function setup() {
  const host = document.createElement('div')
  document.body.append(host)
  const root = createRoot(host)
  const body = createRef<HTMLDivElement>()
  const animate = vi.fn()
  const draw = (state: { welcome: boolean; sent: boolean; draft: boolean }) =>
    act(() =>
      root.render(
        <div ref={body}>
          <WelcomeHandoff bodyRef={body} conversationId="c" {...state} />
          <footer
            ref={(node) => {
              if (!node) return
              node.animate = animate
              node.getBoundingClientRect = () =>
                ({ top: node.dataset.welcome ? 300 : 700 }) as DOMRect
            }}
            data-welcome={state.welcome || undefined}
          />
        </div>,
      ),
    )
  return { animate, draw }
}

it('glides once when the draft becomes a session, before its message shows', () => {
  const { animate, draw } = setup()
  draw({ welcome: true, sent: false, draft: true })
  draw({ welcome: false, sent: false, draft: false })
  expect(animate).toHaveBeenCalledTimes(1)
  expect(animate.mock.calls[0][0][0]).toEqual({
    transform: 'translateY(-400px)',
  })
  draw({ welcome: false, sent: true, draft: false })
  expect(animate).toHaveBeenCalledTimes(1)
})

it('stays put when the welcome ends for another reason', () => {
  const { animate, draw } = setup()
  draw({ welcome: true, sent: false, draft: true })
  draw({ welcome: false, sent: false, draft: true })
  expect(animate).not.toHaveBeenCalled()
})
