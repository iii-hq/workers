// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { openNamedWindow, rememberChatWindowSize } from './chat-window-browser'

/** The features the next window would open with. */
function features(availWidth = 1920, availHeight = 1080): string {
  const open = vi.fn()
  openNamedWindow(
    { open, screen: { availWidth, availHeight } } as unknown as Window,
    'x',
  )
  return open.mock.calls[0][2]
}
function resize(width: number, height: number) {
  Object.assign(window, { innerWidth: width, innerHeight: height })
  window.dispatchEvent(new Event('resize'))
  vi.advanceTimersByTime(300)
}
const menubar = (visible: boolean) => vi.stubGlobal('menubar', { visible })

beforeEach(() => {
  vi.useFakeTimers()
  localStorage.clear()
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe("the size of a chat's window", () => {
  it('is 1080 x 800 the first time, and never more than the screen', () => {
    expect(features()).toBe('popup=yes,width=1080,height=800')
    expect(features(1024, 700)).toBe('popup=yes,width=1024,height=700')
  })

  it('is the size the last one had', () => {
    menubar(false)
    const stop = rememberChatWindowSize()
    resize(900, 1000)
    stop()
    resize(500, 500)
    expect(features()).toBe('popup=yes,width=900,height=1000')
  })

  it('does not take over the size of a browser tab', () => {
    menubar(true)
    rememberChatWindowSize()
    resize(1900, 1000)
    expect(features()).toBe('popup=yes,width=1080,height=800')
  })

  it('starts over when what is stored makes no sense', () => {
    for (const stored of ['{broken', '{"width":"a"}', 'null']) {
      localStorage.setItem('iii-chat-window-size', stored)
      expect(features()).toBe('popup=yes,width=1080,height=800')
    }
  })
})
