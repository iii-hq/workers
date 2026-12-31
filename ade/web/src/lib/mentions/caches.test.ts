import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getMentionProvidersSnapshot, loadMentionProviders } from './providers'
import {
  iiiMentionRuntime,
  type MentionRuntime,
  setMentionRuntime,
} from './runtime'
import { searchMentionProvider } from './search'
import type { MentionProvider, MentionView } from './types'
import {
  getMentionViewState,
  mentionRenamed,
  primeMentionView,
  requestMentionView,
} from './views'

const kanban: MentionProvider = {
  v: 1,
  name: 'kanban',
  label: 'Tickets',
  search: 'kanban::mention::search',
  getFunctionId: 'kanban::mention::get',
}

function fakeRuntime(views: Record<string, MentionView | null | Error>) {
  const runtime = {
    listProviders: vi.fn(async () => [kanban]),
    search: vi.fn(async () => [{ id: 'u1', label: 'Fix login' }]),
    get: vi.fn(async (_provider: MentionProvider, id: string) => {
      const view = views[id]
      if (view instanceof Error) throw view
      return view ?? null
    }),
  } satisfies MentionRuntime
  setMentionRuntime(runtime)
  return runtime
}

beforeEach(() => {
  vi.useRealTimers()
})

afterEach(() => {
  setMentionRuntime(iiiMentionRuntime)
})

describe('mention providers', () => {
  it('load once while fresh, and reload when forced', async () => {
    const runtime = fakeRuntime({})
    await Promise.all([loadMentionProviders(), loadMentionProviders()])
    await loadMentionProviders()
    expect(runtime.listProviders).toHaveBeenCalledTimes(1)
    expect(getMentionProvidersSnapshot().byName.get('kanban')).toBe(kanban)
    await loadMentionProviders({ force: true })
    expect(runtime.listProviders).toHaveBeenCalledTimes(2)
  })

  it('find an oddly named provider among all functions, and keep it after a small load', async () => {
    const runtime = fakeRuntime({})
    const odd = { ...kanban, name: 'odd', getFunctionId: 'odd::lookup' }
    runtime.listProviders.mockImplementation((async ({ all = false } = {}) =>
      all ? [kanban, odd] : [kanban]) as typeof runtime.listProviders)
    const names = () =>
      getMentionProvidersSnapshot().providers.map(({ name }) => name)
    await loadMentionProviders()
    expect(names()).toEqual(['kanban'])
    // A fresh list is no reason to skip it, nor is a small load under way.
    await Promise.all([
      loadMentionProviders({ force: true }),
      loadMentionProviders({ all: true }),
    ])
    expect(names()).toEqual(['kanban', 'odd'])
    await loadMentionProviders({ force: true })
    expect(names()).toEqual(['kanban', 'odd'])
  })

  it('keep the last good list when a reload fails', async () => {
    const runtime = fakeRuntime({})
    await loadMentionProviders()
    runtime.listProviders.mockRejectedValueOnce(new Error('down'))
    await loadMentionProviders({ force: true })
    expect(getMentionProvidersSnapshot()).toMatchObject({ status: 'ready' })
    expect(getMentionProvidersSnapshot().providers).toEqual([kanban])
  })
})

describe('mention views', () => {
  it('resolve, report missing ids and unknown providers', async () => {
    fakeRuntime({ u1: { id: 'u1', label: 'Fix login' } })
    await requestMentionView('kanban', 'u1')
    expect(getMentionViewState('kanban', 'u1')).toEqual({
      status: 'ready',
      view: { id: 'u1', label: 'Fix login' },
    })
    await requestMentionView('kanban', 'gone')
    expect(getMentionViewState('kanban', 'gone')).toEqual({ status: 'missing' })
    await requestMentionView('calendar', 'x')
    expect(getMentionViewState('calendar', 'x')).toEqual({
      status: 'unknown-provider',
    })
  })

  it('look through every function, once no page waits, before saying that nobody provides it', async () => {
    const odd = { ...kanban, name: 'odd', getFunctionId: 'odd::lookup' }
    const runtime = fakeRuntime({ u1: { id: 'u1', label: 'Fix login' } })
    let quiet = () => {}
    const whenQuiet = vi.fn(
      () => new Promise<void>((resolve) => (quiet = resolve)),
    )
    Object.assign(runtime, { whenQuiet })
    runtime.listProviders.mockImplementation((async ({ all = false } = {}) =>
      all ? [kanban, odd] : [kanban]) as typeof runtime.listProviders)
    const asked = requestMentionView('odd', 'u1')
    await vi.waitFor(() => expect(whenQuiet).toHaveBeenCalled())
    expect(getMentionViewState('odd', 'u1')).toEqual({ status: 'loading' })
    expect(runtime.listProviders).toHaveBeenCalledTimes(1)
    quiet()
    await asked
    expect(getMentionViewState('odd', 'u1')).toMatchObject({ status: 'ready' })
  })

  it('do not call a provider unknown when the functions could not be read', async () => {
    const runtime = fakeRuntime({})
    await loadMentionProviders()
    runtime.listProviders.mockRejectedValueOnce(new Error('down'))
    await requestMentionView('calendar', 'x')
    expect(getMentionViewState('calendar', 'x')).toMatchObject({
      status: 'error',
    })
  })

  it('share one call between concurrent readers and cache the answer', async () => {
    const runtime = fakeRuntime({ u1: { id: 'u1', label: 'Fix login' } })
    await Promise.all([
      requestMentionView('kanban', 'u1'),
      requestMentionView('kanban', 'u1'),
    ])
    await requestMentionView('kanban', 'u1')
    expect(runtime.get).toHaveBeenCalledTimes(1)
  })

  it('show a primed search row at once, then refresh it', async () => {
    const runtime = fakeRuntime({
      u1: { id: 'u1', label: 'Fix login (fresh)' },
    })
    primeMentionView('kanban', { id: 'u1', label: 'Fix login', hint: 'KAN-1' })
    expect(getMentionViewState('kanban', 'u1')).toMatchObject({
      status: 'ready',
      view: { label: 'Fix login', hint: 'KAN-1' },
    })
    await requestMentionView('kanban', 'u1')
    expect(runtime.get).toHaveBeenCalledTimes(1)
    expect(getMentionViewState('kanban', 'u1')).toMatchObject({
      view: { label: 'Fix login (fresh)' },
    })
  })

  it('keep a shown view when its refresh fails', async () => {
    fakeRuntime({ u1: new Error('worker restarting') })
    primeMentionView('kanban', { id: 'u1', label: 'Fix login' })
    await requestMentionView('kanban', 'u1')
    expect(getMentionViewState('kanban', 'u1')).toMatchObject({
      status: 'ready',
      view: { label: 'Fix login' },
    })
  })
})

describe('a renamed item', () => {
  const labelOf = (id: string) => {
    const state = getMentionViewState('kanban', id)
    return state.status === 'ready' ? state.view.label : state.status
  }

  it('keeps its newest name when an older event comes after it', async () => {
    const runtime = fakeRuntime({ u1: { id: 'u1', label: 'First' } })
    await requestMentionView('kanban', 'u1')
    // What reads it after the rename fails, so only the events tell.
    runtime.get.mockRejectedValue(new Error('down'))
    mentionRenamed('kanban', 'u1', 'Third', 3_000)
    await vi.waitFor(() => expect(runtime.get).toHaveBeenCalledTimes(2))
    mentionRenamed('kanban', 'u1', 'Second', 2_000)
    expect(labelOf('u1')).toBe('Third')
    expect(runtime.get).toHaveBeenCalledTimes(2)
    // Also when the newest said what was shown already.
    mentionRenamed('kanban', 'u1', 'Third', 5_000)
    mentionRenamed('kanban', 'u1', 'Fourth', 4_000)
    expect(labelOf('u1')).toBe('Third')
    mentionRenamed('kanban', 'u1', 'Sixth', 6_000)
    expect(labelOf('u1')).toBe('Sixth')
  })

  it('keeps the name it was read under when an older event comes late', async () => {
    const at = (ms: number) => new Date(ms).toISOString()
    const runtime = fakeRuntime({
      u1: { id: 'u1', label: 'Third', updated_at: at(3_000) },
    })
    await requestMentionView('kanban', 'u1')
    runtime.get.mockRejectedValue(new Error('down'))
    mentionRenamed('kanban', 'u1', 'Second', 2_000)
    expect(labelOf('u1')).toBe('Third')
    mentionRenamed('kanban', 'u1', 'Fourth', 4_000)
    expect(labelOf('u1')).toBe('Fourth')
  })

  it('does not get its old name back from a read that a full cache forgot', async () => {
    const runtime = fakeRuntime({})
    let answer: (view: MentionView) => void = () => {}
    await loadMentionProviders()
    runtime.get.mockImplementationOnce(
      () => new Promise((resolve) => (answer = resolve)),
    )
    runtime.get.mockResolvedValue({ id: 'u1', label: 'New' })
    const read = requestMentionView('kanban', 'u1')
    await vi.waitFor(() => expect(runtime.get).toHaveBeenCalledTimes(1))
    mentionRenamed('kanban', 'u1', 'New', 1_000)
    for (let i = 0; i < 600; i += 1)
      primeMentionView('kanban', { id: `other-${i}`, label: `Other ${i}` })
    answer({ id: 'u1', label: 'Old' })
    await read
    expect(labelOf('u1')).toBe('New')
  })
})

describe('mention search', () => {
  it('shares identical asks and does not cache failures', async () => {
    const runtime = fakeRuntime({})
    const ask = () => searchMentionProvider(kanban, ' fix ', { limit: 4 })
    await Promise.all([ask(), ask()])
    expect(runtime.search).toHaveBeenCalledTimes(1)
    expect(runtime.search).toHaveBeenCalledWith(kanban, {
      query: 'fix',
      limit: 4,
      context: undefined,
    })

    runtime.search.mockRejectedValueOnce(new Error('boom'))
    await expect(
      searchMentionProvider(kanban, 'other', { limit: 4 }),
    ).rejects.toThrow('boom')
    await searchMentionProvider(kanban, 'other', { limit: 4 })
    expect(runtime.search).toHaveBeenCalledTimes(3)
  })

  it('gives up on a provider that does not answer', async () => {
    vi.useFakeTimers()
    const runtime = fakeRuntime({})
    runtime.search.mockImplementationOnce(() => new Promise(() => {}))
    const pending = searchMentionProvider(kanban, 'slow', { limit: 4 })
    const settled = expect(pending).rejects.toThrow('timed out')
    await vi.advanceTimersByTimeAsync(3_000)
    await settled
  })
})
