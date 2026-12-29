// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { WorkspaceLayoutSource } from '@/lib/workspace-tabs'
import { useOnceLaidOut } from './use-once-laid-out'

const open = vi.fn()
let root: Root
const layoutIs = (source: WorkspaceLayoutSource) =>
  act(async () => root.render(<Page source={source} />))
const pass = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

function Page({ source }: { source: WorkspaceLayoutSource }) {
  useOnceLaidOut(source, open)
  return null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  open.mockClear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it("opens with the server's layout, and not again for each drawing", async () => {
  await layoutIs('pending')
  await pass(60_000)
  expect(open).not.toHaveBeenCalled()
  await layoutIs('server')
  await layoutIs('server')
  expect(open).toHaveBeenCalledOnce()
})

it("waits for the server's layout when it could not be read at first", async () => {
  await layoutIs('local')
  await pass(6_000)
  expect(open).not.toHaveBeenCalled()
  await layoutIs('server')
  expect(open).toHaveBeenCalledOnce()
  await pass(60_000)
  expect(open).toHaveBeenCalledOnce()
})

it('takes the layout of this browser where the engine keeps none', async () => {
  await layoutIs('local')
  await pass(8_000)
  expect(open).toHaveBeenCalledOnce()
})
