// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { RunningVersions } from '@/lib/release-stage'

const engine = vi.hoisted(() => ({
  listeners: new Set<(state: string) => void>(),
  call: vi.fn(),
  bootstrap: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    engine.bootstrap()
    return {
      call: engine.call,
      addConnectionStateListener: (listener: (state: string) => void) => {
        engine.listeners.add(listener)
        return () => engine.listeners.delete(listener)
      },
    }
  },
}))
vi.mock('@/lib/home-runtime', () => ({
  fetchHomeRuntime: async () => ({ adeVersion: '1.18.4' }),
}))

import { useRunningVersions, useStageIcon } from './use-running-versions'

let root: Root
let seen: RunningVersions

function Probe({ enabled }: { enabled: boolean }) {
  seen = useRunningVersions(enabled)
  // A test page always counts as a development page.
  useStageIcon({ ...seen, devPage: false })
  return null
}
const mount = (enabled: boolean) =>
  act(async () => root.render(<Probe enabled={enabled} />))
const say = (state: string) =>
  act(async () => {
    for (const listener of engine.listeners) listener(state)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  engine.call.mockReset()
  engine.bootstrap.mockReset()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('asks the engine again on every connection, and stops with the page', async () => {
  engine.call
    .mockResolvedValueOnce({ version: '0.28.1-alpha.4' })
    .mockResolvedValueOnce({ version: '0.28.2' })
  await mount(true)
  await say('connected')
  expect(engine.call).toHaveBeenCalledWith('engine::health::check', {})
  expect(seen).toMatchObject({ ade: '1.18.4', engine: '0.28.1-alpha.4' })
  await say('reconnecting')
  expect(engine.call).toHaveBeenCalledTimes(1)
  await say('connected')
  expect(seen.engine).toBe('0.28.2')
  await act(async () => root.render(null))
  expect(engine.listeners.size).toBe(0)
})

it('drops the version of an engine that is gone, and a late answer of it', async () => {
  let answerLate = (_health: { version: string }) => {}
  engine.call
    .mockResolvedValueOnce({ version: '0.28.1-alpha.4' })
    .mockReturnValueOnce(new Promise((done) => (answerLate = done)))
    .mockRejectedValueOnce(new Error('function not found'))
  document.head.innerHTML = '<link rel="icon" href="./icons/icon.svg">'
  const icon = () =>
    document.querySelector<HTMLLinkElement>('link[rel="icon"]')?.href
  await mount(true)
  await say('connected')
  expect(icon()).toMatch(/\/icons\/icon-night\.svg$/)
  await say('connected')
  await say('connected')
  expect(seen.engine).toBeUndefined()
  expect(icon()).toMatch(/\/icons\/icon\.svg$/)
  await act(async () => answerLate({ version: '0.28.1-alpha.4' }))
  expect(seen.engine).toBeUndefined()
})

it('tries again when the page could not connect at first', async () => {
  vi.useFakeTimers()
  engine.bootstrap.mockImplementationOnce(() => {
    throw new Error('/runtime failed')
  })
  engine.call.mockResolvedValue({ version: '0.28.2-rc.1' })
  await mount(true)
  expect(engine.listeners.size).toBe(0)
  await act(async () => vi.advanceTimersByTimeAsync(1000))
  await say('connected')
  expect(seen.engine).toBe('0.28.2-rc.1')
})

it('names no engine version when the engine has no health check', async () => {
  engine.call.mockRejectedValue(new Error('function not found'))
  await mount(true)
  await say('connected')
  expect(seen.engine).toBeUndefined()
})

it('asks nothing in the demo', async () => {
  await mount(false)
  expect(engine.listeners.size).toBe(0)
  expect(seen).toEqual({ devPage: false, ade: undefined, engine: undefined })
})
