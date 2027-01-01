// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload: Wire) => Promise<unknown>>(),
  news: null as null | ((raw: unknown) => void),
  observed: [] as unknown[],
  off: vi.fn(),
}))
type Wire = Record<string, unknown>
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'b1',
    call: mocks.call,
    on: (_: string, handler: (raw: unknown) => void) => {
      mocks.news = handler
      return mocks.off
    },
    observe: (source: unknown) => {
      mocks.observed.push(source)
      return mocks.off
    },
  }),
}))

import {
  chooseSetup,
  endSetup,
  folderSetup,
  followedWorktree,
  reloadSetupsForTests,
  resumesSetup,
  spendResume,
} from './chat-folder-setup'

const CREATE = 'shell::worktree::create'
const GET = 'shell::worktree::setup::get'
const CANCEL = 'shell::worktree::setup::cancel'
const made = { path: '/w/a.x', folder: '/w/a.x/web', branch: 'x' }
const request = { path: '/w/a/web', from_remote: true }
const wire = (id: unknown, over: Wire = {}) => ({
  id,
  revision: 1,
  phase: 'running',
  started_at_ms: 1,
  steps: [{ id: 'fetch', label: 'Fetch base branch', status: 'running' }],
  ...over,
})
const asked = (id: string) =>
  mocks.call.mock.calls.filter(([one]) => one === id).map(([, p]) => p)

/** What the worker knows, by setup id. */
let worker: Map<unknown, Wire>
let create: (id: unknown) => Promise<unknown>
let locks: Set<string>
beforeEach(() => {
  reloadSetupsForTests()
  sessionStorage.clear()
  worker = new Map()
  mocks.observed = []
  mocks.off.mockClear()
  create = () => new Promise(() => {})
  mocks.call.mockReset().mockImplementation(async (id, { setup, id: one }) => {
    if (id === CREATE) {
      worker.set(setup, wire(setup))
      return create(setup).catch((err: Error) => {
        // The worker's own word, not a lost connection.
        if (err.message.startsWith('S'))
          worker.set(setup, wire(setup, { revision: 8, phase: 'failed' }))
        throw err
      })
    }
    const known = worker.get(one)
    if (id === CANCEL && known?.phase === 'running') {
      const over = wire(one, { revision: 9, phase: 'cancelled' })
      worker.set(one, over)
      return { cancelled: true, setup: over }
    }
    return { setup: known ?? null }
  })
  locks = new Set()
  vi.stubGlobal('navigator', {
    locks: {
      request: async (
        name: string,
        _: unknown,
        use: (lock: object | null) => unknown,
      ) => {
        if (locks.has(name)) return use(null)
        locks.add(name)
        await use({})
        locks.delete(name)
      },
    },
  })
})
const start = (chat: string, from = 'main') =>
  followedWorktree(chat, request, from)
const running = (chat: string) =>
  vi.waitFor(() => expect(folderSetup(chat)?.phase).toBe('running'))

it('shows each step as the worker tells it, and never an older one', async () => {
  let ready = (_: unknown) => {}
  create = () => new Promise((resolve) => (ready = resolve))
  const start1 = start('a')
  await running('a')
  const [{ setup: id }] = asked(CREATE)
  expect(asked(CREATE)[0]).toEqual({ ...request, setup: id })
  expect(mocks.observed).toEqual([
    {
      function_id: 'shell::worktree::setup::on-changed',
      filters: { 'input.id': { $eq: id } },
    },
  ])
  mocks.news?.(wire(id, { revision: 5, branch: 'x' }))
  mocks.news?.(wire(id, { revision: 4 }))
  mocks.news?.(wire('of another chat', { revision: 9 }))
  expect(folderSetup('a')).toMatchObject({ revision: 5, branch: 'x' })
  ready(made)
  expect(await start1).toEqual(made)
  expect(mocks.off).toHaveBeenCalledTimes(2)
  endSetup('a')
  expect(folderSetup('a')).toBeNull()
})

it('goes on in the folder itself, and stops the worktree', async () => {
  const one = start('a')
  await running('a')
  expect(chooseSetup('a', 'local')).toBe(true)
  expect(await one).toBe('local')
  expect(folderSetup('a')).toBeNull()
  expect(asked(CANCEL)).toEqual([{ id: asked(CREATE)[0].setup }])
})

it('keeps a failure on the card until the person decides', async () => {
  create = () => Promise.reject(new Error('S216: disk full'))
  const one = start('a')
  await vi.waitFor(() =>
    expect(folderSetup('a')).toMatchObject({
      phase: 'failed',
      error: 'disk full',
    }),
  )
  create = async () => made
  chooseSetup('a', 'again')
  expect(await one).toEqual(made)
  const [first, second] = asked(CREATE)
  expect(second.setup).not.toBe(first.setup)
})

it('says at once that a folder can have none', async () => {
  const none = Object.assign(new Error('S223: not in a git repository'), {
    code: 'S223',
  })
  create = () => Promise.reject(none)
  await expect(start('a')).rejects.toBe(none)
  expect(folderSetup('a')?.phase).not.toBe('failed')
})

it('takes a worktree that is there after all, without the answer', async () => {
  create = () => Promise.reject(new Error('connection lost'))
  const get = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) => {
    if (id === GET) throw new Error('connection lost')
    return get?.(id, payload)
  })
  const one = start('a')
  await vi.waitFor(() => expect(folderSetup('a')?.phase).toBe('failed'))
  const [{ setup: id }] = asked(CREATE)
  mocks.news?.(wire(id, { revision: 7, phase: 'done', answer: made }))
  expect(await one).toEqual(made)
})

it('waits on when only the connection went', async () => {
  vi.useFakeTimers()
  create = () => Promise.reject(new Error('connection lost'))
  const one = start('a')
  await vi.advanceTimersByTimeAsync(10)
  expect(folderSetup('a')?.phase).toBe('running')
  const { setup: id } = asked(CREATE)[0]
  worker.set(id, wire(id, { revision: 7, phase: 'done', answer: made }))
  await vi.advanceTimersByTimeAsync(1_000)
  expect(await one).toEqual(made)
  vi.useRealTimers()
})

it('is found again by a reloaded page, once, and finishes there', async () => {
  void start('a')
  await running('a')
  reloadSetupsForTests()
  await vi.waitFor(() => expect(locks.size).toBe(0))
  expect(await resumesSetup('a')).toBe(true)
  // The card comes with the message, not before it is sent again.
  expect(folderSetup('a')).toBeNull()
  spendResume('a')
  expect(await resumesSetup('a')).toBe(false)
  const { setup: id } = asked(CREATE)[0]
  worker.set(id, wire(id, { revision: 7, phase: 'done', answer: made }))
  expect(await start('a')).toEqual(made)
  expect(asked(CREATE)).toHaveLength(1)
})

it('is not taken by a copy of the tab, nor when its message came back', async () => {
  void start('a')
  await running('a')
  reloadSetupsForTests()
  locks.add('iii-chat-setup:a')
  expect(await resumesSetup('a')).toBe(false)
  // Nor by its next reload, when the first tab has sent it.
  reloadSetupsForTests()
  locks.clear()
  expect(await resumesSetup('a')).toBe(false)
  // Nor when it came back to the composer.
  void start('b')
  await running('b')
  endSetup('b')
  reloadSetupsForTests()
  expect(await resumesSetup('b')).toBe(false)
})

it('sends nothing by itself behind a worktree that is long done', async () => {
  const late = vi.spyOn(performance, 'now')
  for (const [chat, now, goes] of [
    ['a', 5_000, true],
    ['b', 3_600_000, false],
  ] as const) {
    void start(chat)
    await running(chat)
    const { setup: id } = asked(CREATE).at(-1) ?? {}
    worker.set(id, wire(id, { phase: 'done', answer: made }))
    reloadSetupsForTests()
    await vi.waitFor(() => expect(locks.size).toBe(0))
    late.mockReturnValue(now)
    expect(await resumesSetup(chat)).toBe(goes)
  }
  late.mockRestore()
})

it('makes a new one when the old is gone, or for another folder', async () => {
  void start('a')
  await running('a')
  reloadSetupsForTests()
  worker.clear()
  create = async () => made
  expect(await start('a')).toEqual(made)
  expect(asked(CREATE)).toHaveLength(2)
  expect(await start('a', 'elsewhere')).toEqual(made)
  expect(asked(CREATE)).toHaveLength(3)
})

it('leaves nothing for the next try after a stop, but one that was done', async () => {
  const one = start('a')
  await running('a')
  chooseSetup('a', 'stop')
  await expect(one).rejects.toThrow('stopped')
  endSetup('a')
  await vi.waitFor(() => expect(sessionStorage.length).toBe(0))
  const two = start('a')
  await running('a')
  const { setup: id } = asked(CREATE)[1]
  worker.set(id, wire(id, { revision: 7, phase: 'done', answer: made }))
  chooseSetup('a', 'stop')
  await expect(two).rejects.toThrow('stopped')
  endSetup('a')
  expect(await start('a')).toEqual(made)
  expect(asked(CREATE)).toHaveLength(2)
})

it('leaves a send by hand alone, whatever the reload finds later', async () => {
  void start('a')
  await running('a')
  reloadSetupsForTests()
  await vi.waitFor(() => expect(locks.size).toBe(0))
  // Gone with its worker, and nobody has said so yet.
  let answer = () => {}
  mocks.call.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = () => resolve({ setup: null })
      }),
  )
  const before = asked(GET).length
  const resumes = resumesSetup('a')
  await vi.waitFor(() => expect(asked(GET)).toHaveLength(before + 1))
  spendResume('a')
  void start('a')
  await running('a')
  answer()
  expect(await resumes).toBe(false)
  expect(folderSetup('a')?.phase).toBe('running')
  expect(await resumesSetup('a')).toBe(false)
})

it('fails for good when it ran on after a first failure', async () => {
  create = () => Promise.reject(new Error('connection lost'))
  const all = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) => {
    if (id === GET) throw new Error('connection lost')
    return all?.(id, payload)
  })
  void start('a')
  await vi.waitFor(() => expect(folderSetup('a')?.phase).toBe('failed'))
  const [{ setup: id }] = asked(CREATE)
  mocks.news?.(wire(id, { revision: 5 }))
  expect(folderSetup('a')?.phase).toBe('running')
  mocks.news?.(wire(id, { revision: 6, phase: 'failed', error: 'disk full' }))
  expect(folderSetup('a')).toMatchObject({
    phase: 'failed',
    error: 'disk full',
  })
})

it('says that it failed also when only the news of it arrives', async () => {
  vi.useFakeTimers()
  void start('a')
  await vi.advanceTimersByTimeAsync(10)
  const [{ setup: id }] = asked(CREATE)
  mocks.news?.(wire(id, { revision: 6, phase: 'failed', error: 'disk full' }))
  expect(folderSetup('a')?.phase).toBe('running')
  await vi.advanceTimersByTimeAsync(5_000)
  expect(folderSetup('a')).toMatchObject({
    phase: 'failed',
    error: 'disk full',
  })
  vi.useRealTimers()
})
