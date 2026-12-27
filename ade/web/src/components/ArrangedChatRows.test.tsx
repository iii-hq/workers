// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useOpenChat } from '@/lib/open-chats'
import { readSidebarRowLayout } from '@/lib/sidebar-row-layout-store'
import { ArrangedChatRows } from './ArrangedChatRows'

const worker = vi.hoisted(() => ({
  /** An older one has none of the functions, and never rings. */
  isOld: false,
  change: undefined as unknown,
  calls: [] as string[],
  rung: new Map<string, () => void>(),
  observed: [] as string[],
  stopped: 0,
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'window',
    on: (id: string, handler: () => void) => {
      worker.rung.set(`${id}::window`, handler)
      return () => worker.rung.delete(`${id}::window`)
    },
    observe: (source: string, target: string) => {
      worker.observed.push(source)
      // Each new observer is rung once.
      if (!worker.isOld) queueMicrotask(() => worker.rung.get(target)?.())
      return () => {
        worker.stopped += 1
      }
    },
    call: async (name: string) => {
      worker.calls.push(name)
      if (worker.isOld) throw new Error('function_not_found')
      return name.endsWith('read') ? { change: worker.change } : { ok: true }
    },
  }),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [
      { id: 'chat' },
      { id: 'helper', parentId: 'chat' },
      { id: 'elsewhere' },
    ],
  }),
}))

function Window() {
  useOpenChat('chat')
  return <ArrangedChatRows />
}

let root: Root
const open = () => act(async () => root.render(<Window />))
const ring = () =>
  act(async () => {
    for (const handler of worker.rung.values()) handler()
  })
const asks = (id: string, session_id: string) => {
  const items = [{ item: 'pull_request', line: 'top', at: 0 }]
  worker.change = { id, session_id, items, reset: false }
}
const first = () => readSidebarRowLayout().top[0].id

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  Object.assign(worker, { isOld: false, change: undefined, stopped: 0 })
  worker.calls = []
  worker.observed = []
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('shows what an agent arranges for the chat this window has open', async () => {
  await open()
  expect(worker.calls).toEqual(['ade::chat-rows::read'])
  asks('one', 'elsewhere')
  await ring()
  expect(first()).toBe('projectIcon')
  asks('two', 'chat')
  await ring()
  expect(first()).toBe('pullRequest')
  expect(worker.calls.at(-1)).toBe('ade::chat-rows::shown')
})

it('shows it for a sub-agent of that chat, too', async () => {
  asks('three', 'helper')
  await open()
  expect(first()).toBe('pullRequest')
})

it('does nothing with a worker that has none of it', async () => {
  vi.useFakeTimers()
  const errors = vi.spyOn(console, 'error')
  worker.isOld = true
  await open()
  await act(async () => vi.advanceTimersByTimeAsync(120_000))
  expect(worker.observed).toEqual(['ade::chat-rows::on-changed'])
  expect(worker.calls).toEqual([])
  // Rung all the same, it asks once and is quiet about the answer.
  await ring()
  await act(async () => vi.advanceTimersByTimeAsync(120_000))
  expect(worker.calls).toEqual(['ade::chat-rows::read'])
  expect(errors).not.toHaveBeenCalled()
})

it('stops with the window', async () => {
  await open()
  act(() => root.render(null))
  expect(worker.stopped).toBe(1)
  expect(worker.rung.size).toBe(0)
})
