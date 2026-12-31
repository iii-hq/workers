// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const engine = vi.hoisted(() => ({
  call: vi.fn(),
  limits: vi.fn(),
  worker: () => {},
  connected: (_state: string) => {},
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: (id: string, payload: unknown) =>
      id === 'harness::limits::get'
        ? engine.limits(payload)
        : engine.call(id, payload),
    addConnectionStateListener: (listener: (state: string) => void) => {
      engine.connected = listener
      listener('connected')
      return () => {}
    },
  }),
}))
vi.mock('./use-workers-changed', () => ({
  useWorkersChanged: ({ onChange }: { onChange: () => void }) => {
    engine.worker = onChange
  },
}))

import { useClaudePermissionMode } from './use-claude-permission-mode'

let root: Root
let mode: string | null
let limited: boolean | null
let card = () => {}
const onAskChanged = (_id: string, onEvent: () => void) => {
  card = onEvent
  return () => {}
}
function Probe({ id, moment }: { id: string | null; moment: string }) {
  ;({ mode, limited } = useClaudePermissionMode(id, moment, onAskChanged))
  return null
}
const show = (id: string | null, moment = 'open') =>
  act(async () => root.render(<Probe id={id} moment={moment} />))
const later = (ms = 300) => act(async () => vi.advanceTimersByTimeAsync(ms))
const reports = (next: string) => engine.call.mockResolvedValue({ mode: next })

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  engine.call.mockReset()
  engine.limits.mockReset()
  engine.limits.mockRejectedValue({ code: 'function_not_found' })
  reports('default')
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

// Prevents: "Claude Code asks" for the rest of a turn in which it no longer
// does, after "allow all edits this session" on a card.
it.each([
  ['an answered card', () => card()],
  ['a worker that connects', () => engine.worker()],
  ['the connection that is back', () => engine.connected('connected')],
])('reads again after %s', async (_, happens) => {
  await show('s_1')
  await later()
  expect(mode).toBe('default')
  reports('acceptEdits')
  await act(async () => happens())
  await later()
  expect(mode).toBe('acceptEdits')
})

it('reads again with every message, and once for several at a time', async () => {
  await show('s_1', 'true:1')
  await later()
  engine.call.mockClear()
  reports('bypassPermissions')
  await show('s_1', 'true:2')
  await show('s_1', 'true:3')
  await act(async () => card())
  await later()
  expect(engine.call).toHaveBeenCalledTimes(1)
  expect(mode).toBe('bypassPermissions')
})

it('keeps the last mode when a read fails, and never takes an older answer', async () => {
  await show('s_1')
  await later()
  engine.call.mockRejectedValueOnce(new Error('gone'))
  await show('s_1', 'next')
  await later()
  expect(mode).toBe('default')

  let slow = (_: unknown) => {}
  engine.call.mockReturnValueOnce(
    new Promise((resolve) => {
      slow = resolve
    }),
  )
  await show('s_1', 'slow')
  await later()
  reports('plan')
  await show('s_1', 'fast')
  await later()
  await act(async () => slow({ mode: 'auto' }))
  expect(mode).toBe('plan')
})

it('says whether the harness holds the chat to asking, and keeps it', async () => {
  await show('s_1')
  await later()
  expect(limited).toBe(false)
  engine.limits.mockResolvedValue({ limited: true, always: [] })
  engine.call.mockRejectedValue(new Error('gone'))
  await show('s_1', 'next')
  await later()
  expect([mode, limited]).toEqual(['default', true])
  engine.limits.mockRejectedValue(new Error('gone'))
  await show('s_1', 'later')
  await later()
  expect(limited).toBe(true)
  // Of another chat it isn't known, and a read that failed doesn't say it.
  await show('s_2')
  await later()
  expect(limited).toBeNull()
  await show(null)
  expect(limited).toBe(false)
})

it('shows the mode while the harness has not said', async () => {
  engine.limits.mockReturnValue(new Promise(() => {}))
  reports('bypassPermissions')
  await show('s_1')
  expect(mode).toBe('bypassPermissions')
})

it('asks nothing for a chat that has none, and says nothing of another', async () => {
  await show(null)
  await later()
  expect(engine.call).not.toHaveBeenCalled()
  await show('s_1')
  await later()
  engine.call.mockReturnValue(new Promise(() => {}))
  await show('s_2')
  expect(mode).toBeNull()
})
