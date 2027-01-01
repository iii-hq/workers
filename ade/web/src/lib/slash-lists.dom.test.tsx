// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { type SlashEntries, useSlashEntries } from './slash-lists'

const { call, on, observe, connect } = vi.hoisted(() => ({
  connect: vi.fn(async () => {}),
  call: vi.fn(),
  on: vi.fn(),
  observe: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    await connect()
    return { call, on, observe, browserId: 'b1' }
  },
}))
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

// Prevents: a skill an agent has just written that is missing from the open menu,
// and from one opened within half a minute; and a read for each file of a download.
it('has a new skill at once, and reads once for many', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  let skills = [{ id: 'old', title: 'Old' }]
  let reads = 0
  let hold: Promise<void> | undefined
  call.mockImplementation(async (id: string) => {
    if (id !== 'directory::skills::list') return { functions: [] }
    reads += 1
    const now = skills
    await hold
    return { skills: now }
  })
  let seen: SlashEntries | undefined
  function Menu() {
    seen = useSlashEntries({ harness: undefined, compact: false, leads: false })
    return null
  }
  const names = () => seen?.entries.map((entry) => entry.command)
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Menu />))
  await act(async () => seen?.refresh())
  const [name, changed] = on.mock.calls[0]
  expect(on).toHaveBeenCalledTimes(1)
  expect(observe.mock.calls).toEqual([
    [{ function_id: 'directory::skills::on-change' }, `${name}::b1`],
  ])

  // The read that is under way when the rest arrives doesn't have them.
  let land = () => {}
  hold = new Promise((resolve) => (land = resolve))
  reads = 0
  await act(async () => changed())
  skills = [...skills, { id: 'new', title: 'New' }]
  await act(async () => {
    for (let n = 0; n < 5; n += 1) changed()
  })
  // The menu keeps what it has, and says nothing, until then.
  expect(seen?.note).toBeNull()
  hold = undefined
  await act(async () => land())
  expect(names()).toEqual(['/skill:old', '/skill:new'])
  expect(reads).toBe(2)
  await act(async () => root.unmount())
})

// Prevents: a page that never hears of a new skill, because the engine was away
// when its first menu opened.
it('tries to follow again with the next menu', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.resetModules()
  on.mockClear()
  const fresh = await import('./slash-lists')
  call.mockResolvedValue({ functions: [], skills: [] })
  let seen: SlashEntries | undefined
  function Menu() {
    seen = fresh.useSlashEntries({
      harness: undefined,
      compact: false,
      leads: false,
    })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Menu />))
  connect.mockRejectedValue(new Error('away'))
  await act(async () => seen?.refresh())
  expect(on).not.toHaveBeenCalled()
  connect.mockResolvedValue(undefined)
  await act(async () => seen?.refresh())
  await act(async () => seen?.refresh())
  expect(on).toHaveBeenCalledTimes(1)
  await act(async () => root.unmount())
})
