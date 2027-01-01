// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { type SlashEntries, useSlashEntries } from './slash-lists'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
afterEach(() => vi.unstubAllGlobals())

// Prevents: "No matching command. It goes out as text." for a worker's command,
// because only the skills had come by then.
it('is still loading while the workers have not answered', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  let land = (_: object) => {}
  call.mockImplementation((id: string) =>
    id === 'engine::functions::list'
      ? new Promise((resolve) => (land = resolve))
      : Promise.resolve({ skills: [] }),
  )
  let seen: SlashEntries | undefined
  function Menu() {
    seen = useSlashEntries({ harness: undefined, compact: false, leads: true })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Menu />))
  await act(async () => seen?.refresh())
  expect(seen?.note).toBe('Loading more…')
  await act(async () => land({ functions: [] }))
  expect(seen?.note).toBeNull()
  await act(async () => root.unmount())
})

// Prevents: the same words while an agent that is starting has said "nothing"
// once and is about to be asked again.
it('is still loading until an empty agent has answered twice', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  call.mockImplementation(async () => ({
    commands: [],
    functions: [],
    skills: [],
  }))
  let seen: SlashEntries | undefined
  function Menu() {
    seen = useSlashEntries({ harness: 'acp-late', compact: false, leads: true })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Menu />))
  await act(async () => {
    seen?.refresh()
    await vi.advanceTimersByTimeAsync(1_000)
  })
  expect(seen?.note).toBe('Loading more…')
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1_100)
  })
  expect(seen?.note).toBeNull()
  await act(async () => root.unmount())
  vi.useRealTimers()
})
