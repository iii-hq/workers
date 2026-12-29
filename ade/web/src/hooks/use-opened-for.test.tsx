// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { WorkspaceLayoutSource } from '@/lib/workspace-tabs'
import { useOpenedFor } from './use-opened-for'

let did: string[]
let root: Root
const show = {
  chat: () => did.push('chat'),
  newChat: () => did.push('new chat'),
  search: () => did.push('search'),
}
const openedAt = (address: string) =>
  window.history.replaceState(null, '', address)
const layoutIs = (source: WorkspaceLayoutSource) =>
  act(async () => root.render(<Page source={source} />))
const pass = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

function Page({ source }: { source: WorkspaceLayoutSource }) {
  useOpenedFor(source, show)
  return null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  did = []
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  openedAt('/')
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it.each([
  ['/?shared', ['chat']],
  ['/?open=new-chat', ['chat', 'new chat']],
  ['/?open=search', ['search']],
  ['/', []],
])(
  "shows what %s asks for with the server's layout, once",
  async (address, shown) => {
    openedAt(address)
    await layoutIs('pending')
    await pass(60_000)
    expect(did).toEqual([])
    await layoutIs('server')
    await layoutIs('server')
    expect(did).toEqual(shown)
    expect(window.location.search).toBe('')
  },
)

it("waits for the server's layout when it could not be read at first", async () => {
  openedAt('/?shared')
  await layoutIs('local')
  await pass(6_000)
  expect(did).toEqual([])
  await layoutIs('server')
  await pass(60_000)
  expect(did).toEqual(['chat'])
})

it('takes the layout of this browser where the engine keeps none', async () => {
  openedAt('/?open=new-chat')
  await layoutIs('local')
  await pass(8_000)
  expect(did).toEqual(['chat', 'new chat'])
})

it("opens the chat once more when the server's layout comes later still", async () => {
  openedAt('/?shared')
  await layoutIs('local')
  await pass(8_000)
  expect(did).toEqual(['chat'])
  await layoutIs('server')
  expect(did).toEqual(['chat', 'chat'])
  // From then on it is the person's again.
  await layoutIs('local')
  await layoutIs('server')
  expect(did).toEqual(['chat', 'chat'])
})

it('starts no second chat then', async () => {
  openedAt('/?open=new-chat')
  await layoutIs('local')
  await pass(8_000)
  await layoutIs('server')
  expect(did).toEqual(['chat', 'new chat', 'chat'])
})
