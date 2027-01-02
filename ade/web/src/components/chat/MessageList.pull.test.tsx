// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'

const messages: Message[] = [
  { id: 'u', role: 'user', content: 'Hi', createdAt: 0 },
  { id: 'a', role: 'assistant', content: 'Hello', createdAt: 1 },
]

let root: Root
let now: ReturnType<typeof vi.spyOn>
const list = () =>
  document.querySelector<HTMLElement>('[data-message-list]') as HTMLElement
const state = () => list().dataset.tailScroll

/** jsdom has no layout: the offset, the chat's height and the room for it. */
const layout = { scrollTop: 0, scrollHeight: 0, clientHeight: 0 }
async function scroll(next: Partial<typeof layout>) {
  Object.assign(layout, next)
  await act(async () => list().dispatchEvent(new Event('scroll')))
}

async function touch(type: string, y?: number) {
  const event = new Event(type, { bubbles: true })
  const touches = y === undefined ? [] : [{ clientX: 9, clientY: y }]
  Object.assign(event, { touches })
  await act(async () => list().firstElementChild?.dispatchEvent(event))
}

/** Every observer of the list; jsdom has none. */
let resized: (() => void)[] = []

beforeEach(async () => {
  resized = []
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: ResizeObserverCallback) {
        resized.push(() => callback([], this as unknown as ResizeObserver))
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    media,
    matches: media === '(pointer: coarse)',
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  now = vi.spyOn(performance, 'now').mockReturnValue(10_000)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<MessageList messages={messages} />))
  for (const key of ['scrollTop', 'scrollHeight', 'clientHeight'] as const) {
    Object.defineProperty(list(), key, {
      configurable: true,
      get: () => layout[key],
      set: (value: number) => {
        layout[key] = value
      },
    })
  }
  document.body.appendChild(document.createElement('textarea')).focus()
  // The keyboard leaves 200 of 500 pixels; the reader pulls a little.
  Object.assign(layout, {
    scrollTop: 800,
    scrollHeight: 1000,
    clientHeight: 200,
  })
  await touch('touchstart', 100)
  await touch('touchmove', 130)
  await scroll({ scrollTop: 770 })
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  now.mockRestore()
  vi.unstubAllGlobals()
})

describe('a pull that puts the keyboard away', () => {
  it('stays where one reads when the end comes there', async () => {
    expect(document.activeElement).toBe(document.body)
    expect(state()).toBe('paused')
    await scroll({ scrollTop: 500, clientHeight: 500 })
    await touch('touchend')
    // The message box gets smaller, and the browser says so twice.
    await scroll({ scrollTop: 460, clientHeight: 540 })
    await scroll({})
    expect(state()).toBe('paused')
  })

  it("leaves the list's own rule alone once the page has settled", async () => {
    await touch('touchend')
    now.mockReturnValue(10_800)
    await scroll({ scrollTop: 500, clientHeight: 500 })
    expect(state()).toBe('following')
  })

  it('follows a reader who pushes back to the end', async () => {
    await touch('touchmove', 100)
    await scroll({ scrollTop: 800 })
    expect(state()).toBe('following')
  })

  it('follows in a chat that fits, also without another scroll', async () => {
    // The pull was at the top before the keyboard had gone.
    await scroll({ scrollTop: 0 })
    expect(state()).toBe('paused')
    Object.assign(layout, { scrollHeight: 500, clientHeight: 500 })
    await act(async () => {
      for (const callback of resized) callback()
    })
    expect(state()).toBe('following')
  })

  it('follows in a chat that fits once the keyboard is gone', async () => {
    await scroll({ scrollTop: 0, scrollHeight: 500, clientHeight: 500 })
    expect(state()).toBe('following')
  })
})
