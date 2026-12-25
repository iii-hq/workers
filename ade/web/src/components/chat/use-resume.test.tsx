// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ResumeState } from '@/lib/backend/types'
import { useResume } from './use-resume'

const nothing: ResumeState = {
  how: null,
  turnId: 't1',
  untilMs: null,
  passing: false,
}
const stopped: ResumeState = { ...nothing, how: 'continue' }

let root: Root
let state: ResumeState
let shown: ReturnType<typeof useResume>
const resumeState = vi.fn(async (_id: string) => state)
const resumeTurn = vi.fn(async () => {})
const said: string[] = []
const picked = { model: 'openai::gpt-6-astra' }

function Chat(props: {
  id: string
  idle: boolean
  revision: number
  held: number
}) {
  shown = useResume({
    conversationId: props.id,
    idle: props.idle,
    revision: props.revision,
    held: props.held,
    resumeState,
    resumeTurn,
    picked,
    releasing: async (release, words) => {
      await release().catch((error) => said.push(words(error)))
    },
  })
  return null
}

const pass = (ms = 0) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
async function show(more: Partial<Parameters<typeof Chat>[0]> = {}) {
  await act(async () =>
    root.render(<Chat id="s1" idle revision={1} held={0} {...more} />),
  )
  await pass()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  state = stopped
  said.length = 0
  resumeState.mockReset().mockImplementation(async () => state)
  resumeTurn.mockReset().mockResolvedValue(undefined)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('offers Resume when the harness says how, and asks again when the chat changes', async () => {
  await show()
  expect(shown.resume).toBeDefined()
  state = nothing
  await show({ revision: 2 })
  expect(shown.resume).toBeUndefined()
  state = { ...nothing, how: 'release' }
  await show({ revision: 2, held: 1 })
  expect(shown.resume).toBeDefined()
  await show({ idle: false })
  expect(shown.resume).toBeUndefined()
  expect(resumeState).toHaveBeenCalledTimes(3)
})

it('one click asks once, for the turn it saw, on what the composer shows', async () => {
  let answer = () => {}
  resumeTurn.mockReturnValue(
    new Promise<void>((resolve) => {
      answer = resolve
    }),
  )
  await show()
  await act(async () => void shown.resume?.())
  expect(shown.resuming).toBe(true)
  await act(async () => void shown.resume?.())
  expect(resumeTurn).toHaveBeenCalledExactlyOnceWith('s1', {
    turnId: 't1',
    ...picked,
  })
  state = nothing
  await act(async () => answer())
  await pass()
  expect(shown.resuming).toBe(false)
  expect(shown.resume).toBeUndefined()
})

it('says why it could not, and can be pressed again', async () => {
  resumeTurn.mockRejectedValue(new Error('Codex is not running'))
  await show()
  await act(async () => void (await shown.resume?.()))
  await pass()
  expect(said).toEqual(['could not resume: Codex is not running'])
  expect(shown.resuming).toBe(false)
  expect(shown.resume).toBeDefined()
})

it('a click that ends in a chat left behind changes nothing in the open one', async () => {
  let answer = () => {}
  resumeTurn.mockReturnValueOnce(
    new Promise<void>((resolve) => {
      answer = resolve
    }),
  )
  await show()
  await act(async () => void shown.resume?.())
  await show({ id: 's2' })
  expect(shown.resuming).toBe(false)
  expect(shown.resume).toBeDefined()
  await act(async () => answer())
  await pass()
  expect(shown.resume).toBeDefined()
})

it('comes when a limit has ended', async () => {
  state = { ...nothing, untilMs: Date.now() + 60_000 }
  await show()
  expect(shown.resume).toBeUndefined()
  state = stopped
  await pass(59_000)
  expect(shown.resume).toBeUndefined()
  await pass(2_000)
  expect(shown.resume).toBeDefined()
})

it('asks seldom where nobody answers, and comes once somebody does', async () => {
  resumeState.mockRejectedValue(new Error('no harness'))
  await show()
  for (let step = 0; step < 10; step++) await pass(5_000)
  expect(resumeState).toHaveBeenCalledTimes(5)
  expect(shown.resume).toBeUndefined()
  resumeState.mockImplementation(async () => state)
  await pass(60_000)
  expect(shown.resume).toBeDefined()
  expect(resumeState).toHaveBeenCalledTimes(6)
})

it('asks a server whose clock is behind once a second, not without a pause', async () => {
  state = { ...nothing, untilMs: Date.now() - 30_000 }
  await show()
  await pass(5_000)
  expect(resumeState.mock.calls.length).toBeLessThanOrEqual(6)
})

it('comes by itself once a card is gone or the harness is back', async () => {
  state = { ...nothing, passing: true }
  await show()
  expect(shown.resume).toBeUndefined()
  expect(shown.reading).toBe(false)
  state = stopped
  await pass(5_000)
  expect(shown.resume).toBeDefined()
  const asked = resumeState.mock.calls.length
  await pass(60_000)
  expect(resumeState).toHaveBeenCalledTimes(asked)
})
