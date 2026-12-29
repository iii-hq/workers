/** A made-up browser: its windows, what they share, and how they talk. */

import { vi } from 'vitest'
import type { DraftSync } from '@/hooks/lib/draft-sync'

/** Every channel of the browser; a message reaches all but its sender. */
export const channels = new Set<FakeChannel>()
export class FakeChannel {
  onmessage: ((event: { data: unknown }) => void) | null = null
  constructor() {
    channels.add(this)
  }
  postMessage(data: unknown) {
    for (const other of channels)
      if (other !== this)
        queueMicrotask(() => other.onmessage?.({ data: structuredClone(data) }))
  }
  close() {
    channels.delete(this)
  }
}

/** The events of a window the browser has stopped; the answer lets them in. */
export function stall(channel: FakeChannel): () => void {
  const { onmessage } = channel
  const waiting: { data: unknown }[] = []
  channel.onmessage = (event) => waiting.push(event)
  return () => {
    channel.onmessage = onmessage
    for (const event of waiting) onmessage?.(event)
  }
}

/** The browser's localStorage, shared by its windows. */
export const storage = new Map<string, string>()
export const localStorage = {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => storage.set(key, value),
  removeItem: (key: string) => storage.delete(key),
}

export class FakeWindow extends EventTarget {
  closed = false
  closable = true
  opener: FakeWindow | null = null
  focus = vi.fn()
  reload = vi.fn()
  screen = { availWidth: 1440, availHeight: 900 }
  document = { hasFocus: () => false }
  setTimeout = (run: () => void, ms: number) => setTimeout(run, ms)
  clearTimeout = (timer: number) => clearTimeout(timer)
  localStorage = localStorage
  location: Record<string, unknown>
  constructor(
    public name = '',
    href = 'about:blank',
  ) {
    super()
    const parts = (url: string) => {
      const { origin, pathname, search, hash } = new URL(url)
      return { href: url, origin, pathname, search, hash }
    }
    this.location = {
      ...parts(href),
      reload: this.reload,
      replace: (url: string) => Object.assign(this.location, parts(url)),
    }
  }
  open = vi.fn((_url: string, _name: string, _features: string) => {
    return null as FakeWindow | null
  })
  close = vi.fn(() => {
    if (this.closable) {
      this.closed = true
      this.dispatchEvent(new Event('pagehide'))
    }
  })
}

/** A store in which nobody writes anything. */
export const noDrafts: DraftSync = {
  connectDrafts: () => () => {},
  heardDraft: () => {},
  readDraft: async () => {},
  leaveDrafts: () => {},
}
