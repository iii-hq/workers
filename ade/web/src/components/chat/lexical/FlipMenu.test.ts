// @vitest-environment jsdom
import { expect, it } from 'vitest'
import { stackTop } from './FlipMenu'

// Prevents: a menu that covers the buttons of a banner, or the queue above it.
it('hangs above every layer on the message box', () => {
  document.body.innerHTML = `
    <div data-top="10"></div>
    <div class="composer-queue-layer" data-top="100"></div>
    <section class="composer-banner" data-top="140"></section>
    <div class="composer-shell" data-top="180"><div data-top="190"></div></div>`
  for (const el of document.querySelectorAll<HTMLElement>('[data-top]'))
    el.getBoundingClientRect = () => new DOMRect(0, Number(el.dataset.top))
  const top = () =>
    stackTop(document.querySelector('.composer-shell > div') as HTMLElement)
  expect(top()).toBe(100)
  document.querySelector('.composer-queue-layer')?.remove()
  expect(top()).toBe(140)
  document.querySelector('.composer-banner')?.remove()
  expect(top()).toBe(180)
})
