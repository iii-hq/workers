// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
  functions: [] as string[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/working-dir', () => ({
  fetchNewChatWorkingDir: async () => null,
}))

import { beginChatStart, startNewChat, stopChatStart } from '@/lib/chat-start'
import { noteAhead, takeBackLeftOvers, WAITS_MS } from '@/lib/unused-worktrees'
import {
  BEGINS_MS,
  messageGoesOut,
  notSent,
  waitsAgain,
  writing,
} from '@/lib/worktree-ahead'
import type { Conversation } from '@/types/chat'

const CREATE = 'shell::worktree::create'
const REMOVE = 'shell::worktree::remove'
let settings: unknown
let create: (n: number) => Promise<unknown>
let chats = 0
const chat = (over = {}) =>
  ({
    id: `a-${++chats}`,
    draft: true,
    workingDir: '/w/acme',
    messages: [],
    ...over,
  }) as unknown as Conversation
const asked = (id: string) =>
  mocks.call.mock.calls.filter(([f]) => f === id).map(([, payload]) => payload)
const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms)
const noted = () => localStorage.getItem('iii.worktrees-ahead')

beforeEach(() => {
  vi.useFakeTimers()
  localStorage.clear()
  mocks.functions = ['harness::chat-settings::get', CREATE, REMOVE]
  settings = { worktrees: { new_chats: true, from_remote: true } }
  create = async (n) => ({
    path: `/w/acme.${n}`,
    folder: `/w/acme.${n}`,
    branch: `chat-${n}`,
  })
  mocks.call.mockReset().mockImplementation(async (id, payload) => {
    if (id === 'engine::functions::list') {
      const { prefix } = payload as { prefix: string }
      const known = mocks.functions.filter((f) => f.startsWith(prefix))
      return { functions: known.map((function_id) => ({ function_id })) }
    }
    if (id === 'harness::chat-settings::get') return settings
    if (id === CREATE) return create(asked(CREATE).length)
    return {}
  })
})
afterEach(() => vi.useRealTimers())

it('is ready when the message is sent, and is that chat’s then', async () => {
  const one = chat()
  writing(one, 'F')
  await pass(BEGINS_MS - 1)
  expect(asked(CREATE)).toHaveLength(0)
  writing(one, 'Fix')
  await pass(1)
  expect(asked(CREATE)).toEqual([{ path: '/w/acme', from_remote: true }])
  expect(noted()).toContain('/w/acme.1')

  const start = beginChatStart(one.id)
  messageGoesOut(one.id)
  const where = await startNewChat(one)
  expect(where).toMatchObject({ folder: '/w/acme.1' })
  start?.end()
  expect(asked(CREATE)).toHaveLength(1)
  // Nothing of it is taken back later, neither here nor by another tab.
  expect(noted()).toBeNull()
  notSent(one.id)
  await pass(3 * WAITS_MS)
  expect(asked(REMOVE)).toHaveLength(0)
})

it('comes with the project as it is when the message goes out', async () => {
  let command = 'make old'
  const listed = mocks.call.getMockImplementation()
  mocks.functions.push('harness::projects::list', 'harness::projects::create')
  mocks.call.mockImplementation(async (id, payload) => {
    if (id !== 'harness::projects::list') return listed?.(id, payload)
    const scripts = [{ id: 's', name: 'Setup', command }]
    const project = { id: 'p', name: 'Acme', folders: ['/w/acme'], scripts }
    return { projects: [project], session_roots: [] }
  })
  const one = chat({ projectId: 'p' })
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  expect(asked(CREATE)).toHaveLength(1)
  command = 'make new'
  const begun = beginChatStart(one.id)
  messageGoesOut(one.id)
  const start = await startNewChat(one)
  begun?.end()
  expect(asked(CREATE)).toHaveLength(1)
  expect(start?.worktree?.origin).toMatchObject({
    dir: '/w/acme',
    project: { id: 'p', scripts: [{ command: 'make new' }] },
  })
})

it('goes again when nothing is sent, while each letter keeps it', async () => {
  const one = chat()
  writing(one, 'Fix')
  await pass(WAITS_MS - 1)
  writing(one, 'Fix it')
  await pass(WAITS_MS - 1)
  expect(asked(REMOVE)).toHaveLength(0)
  await pass(1)
  expect(asked(REMOVE)).toEqual([{ path: '/w/acme.1' }])
  expect(noted()).toBeNull()
  writing(one, 'Fix it now')
  await pass(BEGINS_MS)
  expect(asked(CREATE)).toHaveLength(2)
})

it('goes when another folder is picked or the chat is deleted', async () => {
  const one = chat()
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  writing({ ...one, workingDir: '/w/other' }, 'Fix it')
  await pass(BEGINS_MS)
  expect(asked(REMOVE)).toEqual([{ path: '/w/acme.1' }])
  expect(asked(CREATE)[1]).toMatchObject({ path: '/w/other' })
  // Still being made: it goes once it is there.
  let ready = (_: unknown) => {}
  create = () => new Promise((resolve) => (ready = resolve))
  const two = chat()
  writing(two, 'Fix')
  await pass(BEGINS_MS)
  notSent(two.id)
  await pass(0)
  expect(asked(REMOVE)).toHaveLength(1)
  ready({ path: '/w/late', folder: '/w/late', branch: 'late' })
  await pass(0)
  expect(asked(REMOVE)[1]).toEqual({ path: '/w/late' })
})

it('goes when the chat is to work in the current checkout after all', async () => {
  const one = chat()
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  expect(asked(CREATE)).toHaveLength(1)
  // Picked and sent at once, without another letter.
  messageGoesOut(one.id)
  const start = await startNewChat({ ...one, pickedWorktree: false })
  expect(start?.worktree).toBeFalsy()
  await pass(0)
  expect(asked(REMOVE)).toEqual([{ path: '/w/acme.1' }])
  // Or picked while it is written.
  const two = chat()
  writing(two, 'Fix')
  await pass(BEGINS_MS)
  writing({ ...two, pickedWorktree: false }, 'Fix it')
  await pass(BEGINS_MS)
  expect(asked(REMOVE)).toEqual([{ path: '/w/acme.1' }, { path: '/w/acme.2' }])
  expect(asked(CREATE)).toHaveLength(2)
})

it('makes no second one for what is typed while the chat starts', async () => {
  const one = chat()
  const begun = beginChatStart(one.id)
  writing(one, 'and then')
  begun?.end()
  await pass(BEGINS_MS)
  expect(asked(CREATE)).toHaveLength(0)
})

/** A chat whose first message is stopped while its worktree is being made. */
async function stopped() {
  let ready = (_: unknown) => {}
  create = () => new Promise((resolve) => (ready = resolve))
  const one = chat()
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  const begun = beginChatStart(one.id)
  messageGoesOut(one.id)
  void startNewChat(one)
  await pass(0)
  stopChatStart(one.id)
  begun?.end()
  waitsAgain(one)
  return {
    one,
    ready: () => ready({ path: '/w/kept', folder: '/w/kept', branch: 'kept' }),
  }
}

it.each([0, 5_000])(
  'keeps one whose send was stopped while the next message is written (ready after %i ms)',
  async (ms) => {
    const { one, ready } = await stopped()
    setTimeout(ready, ms)
    // Written at for longer than a left-over is kept, then another tab looks.
    for (let minutes = 0; minutes < 25; minutes++) {
      writing(one, `Fix it ${minutes}`)
      await pass(60_000)
    }
    await takeBackLeftOvers()
    expect(asked(REMOVE)).toHaveLength(0)
    beginChatStart(one.id)
    messageGoesOut(one.id)
    expect(await startNewChat(one)).toMatchObject({ folder: '/w/kept' })
    expect(asked(CREATE)).toHaveLength(1)
  },
)

it('is the chat’s when it is sent again before the worktree is there', async () => {
  const { one, ready } = await stopped()
  const begun = beginChatStart(one.id)
  messageGoesOut(one.id)
  const sent = startNewChat(one)
  await pass(0)
  ready()
  expect(await sent).toMatchObject({ folder: '/w/kept' })
  begun?.end()
  // Nothing takes it back, neither this tab nor another one.
  expect(noted()).toBeNull()
  notSent(one.id)
  await pass(3 * WAITS_MS)
  await takeBackLeftOvers()
  expect(asked(REMOVE)).toHaveLength(0)
  expect(asked(CREATE)).toHaveLength(1)
})

it('goes when the chat is deleted after a Stop, before the worktree is there', async () => {
  const { one, ready } = await stopped()
  notSent(one.id)
  ready()
  await pass(0)
  expect(asked(REMOVE)).toEqual([{ path: '/w/kept' }])
  expect(noted()).toBeNull()
})

it('goes when nothing is written after a send was stopped, and the next send makes another', async () => {
  const { one, ready } = await stopped()
  ready()
  await pass(WAITS_MS)
  expect(asked(REMOVE)).toEqual([{ path: '/w/kept' }])
  create = async () => ({ path: '/w/new', folder: '/w/new', branch: 'new' })
  beginChatStart(one.id)
  messageGoesOut(one.id)
  expect(await startNewChat(one)).toMatchObject({ folder: '/w/new' })
})

it('leaves one from another folder behind when the message is sent at once', async () => {
  const one = chat()
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  messageGoesOut(one.id)
  const where = await startNewChat({ ...one, workingDir: '/w/other' })
  expect(where).toMatchObject({ folder: '/w/acme.2' })
  await pass(0)
  expect(asked(REMOVE)).toEqual([{ path: '/w/acme.1' }])
})

it('tries again with the message when it failed ahead of it', async () => {
  const works = create
  create = async () => {
    throw new Error('no space')
  }
  const one = chat()
  writing(one, 'Fix')
  await pass(BEGINS_MS)
  create = works
  messageGoesOut(one.id)
  expect(await startNewChat(one)).toMatchObject({ folder: '/w/acme.2' })
})

it('makes none for a chat that gets none, or that nobody could take back', async () => {
  const begins = async (over = {}, text = 'Fix') => {
    writing(chat(over), text)
    await pass(BEGINS_MS)
  }
  await begins({}, '  ')
  await begins({ draft: false })
  await begins({ keepFolder: true })
  settings = { worktrees: { new_chats: false } }
  await begins()
  settings = { worktrees: { new_chats: true } }
  mocks.functions = mocks.functions.filter((f) => f !== REMOVE)
  await begins()
  expect(asked(CREATE)).toHaveLength(0)
  // Sent before it began.
  mocks.functions.push(REMOVE)
  const one = chat()
  writing(one, 'Fix')
  messageGoesOut(one.id)
  await pass(BEGINS_MS)
  expect(asked(CREATE)).toHaveLength(0)
})

it('removes what a closed tab left, and nothing newer', async () => {
  noteAhead('/w/old')
  await pass(WAITS_MS + 1)
  noteAhead('/w/newer')
  await pass(WAITS_MS)
  await takeBackLeftOvers()
  expect(asked(REMOVE)).toEqual([{ path: '/w/old' }])
  expect(noted()).toContain('/w/newer')
})
