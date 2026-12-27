// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { EmptyState } from './EmptyState'
import { WelcomeHandoff } from './WelcomeHandoff'

const animate = HTMLElement.prototype.animate
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})
afterEach(() => {
  vi.unstubAllGlobals()
  HTMLElement.prototype.animate = animate
})

it('the greeting that fades away brings no second picture along', async () => {
  HTMLElement.prototype.animate = vi.fn(
    () => new EventTarget() as unknown as Animation,
  )
  const bodyRef = createRef<HTMLDivElement>()
  const chat = (welcome: boolean) => (
    <div ref={bodyRef} data-welcome={welcome || undefined}>
      <WelcomeHandoff
        bodyRef={bodyRef}
        welcome={welcome}
        sent={!welcome}
        conversationId="c1"
      />
      {welcome ? <EmptyState variant="ready" /> : null}
      <footer />
    </div>
  )
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(chat(true)))
  const greeting = () => bodyRef.current?.querySelector('.chat-welcome-heading')
  expect(greeting()?.classList).toContain('chat-picture-ground')

  await act(async () => root.render(chat(false)))
  expect(greeting()?.getAttribute('aria-hidden')).toBe('true')
  expect(greeting()?.classList).not.toContain('chat-picture-ground')
  await act(async () => root.unmount())
})
