import { beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
  functions: [] as string[],
  prefill: null as string | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: mocks.call,
    on: () => () => {},
    observe: () => () => {},
  }),
}))
vi.mock('@/lib/working-dir', () => ({
  fetchNewChatWorkingDir: async () => mocks.prefill,
}))

import { setChatCapabilitiesForTests } from './chat-capabilities'
import {
  beginChatStart,
  chatStarted,
  isChatStarting,
  isMakingWorktree,
  onChatStarts,
  startNewChat,
  stopChatStart,
} from './chat-start'

const CREATE = 'shell::worktree::create'
const HARNESS = ['harness::chat-settings::get', 'harness::projects::create']
const made = {
  path: '/w/acme.chat-1',
  folder: '/w/acme.chat-1/web',
  branch: 'chat-1',
  base: 'origin/main',
}
let settings: unknown
let project: Record<string, unknown>
let create: () => Promise<unknown>
let chats = 0
const chat = (over = {}) => ({
  id: `c-${++chats}`,
  draft: true,
  workingDir: '/w/acme/web',
  ...over,
})
const created = () => mocks.call.mock.calls.filter(([id]) => id === CREATE)
const plain = { folder: '/w/acme/web', worktree: null }

beforeEach(() => {
  mocks.functions = [...HARNESS, 'shell::exec', CREATE]
  mocks.prefill = null
  settings = { worktrees: { new_chats: true, from_remote: true } }
  project = { id: 'prj_a', name: 'acme', folders: ['/w/acme'] }
  create = async () => made
  mocks.call.mockReset().mockImplementation(async (id, payload) => {
    if (id === 'engine::functions::list') {
      // The engine lists an internal function only to who asks for those.
      const ask = payload as { prefix: string; include_internal?: boolean }
      return {
        functions: mocks.functions
          .filter((f) => ask.include_internal && f.startsWith(ask.prefix))
          .map((function_id) => ({ function_id })),
      }
    }
    if (id === 'harness::chat-settings::get') return settings
    if (id === 'harness::projects::list')
      return { version: 2, revision: 1, projects: [project] }
    return create()
  })
})

it('makes one worktree for a new chat, from its folder', async () => {
  const first = chat()
  // Two sends at once, and a retry later, work in the same one.
  const [a, b] = await Promise.all([startNewChat(first), startNewChat(first)])
  expect(a).toMatchObject({
    folder: made.folder,
    worktree: made,
    projectId: 'prj_a',
  })
  expect(b).toBe(a)
  expect(await startNewChat(first)).toBe(a)
  expect(created()).toHaveLength(1)
  expect(created()[0][1]).toEqual({
    path: '/w/acme/web',
    from_remote: true,
  })
  // Taken: whatever this id starts next is not in there.
  chatStarted(first.id)
  await startNewChat(first)
  expect(created()).toHaveLength(2)
})

it('decides again when the folder, the project or the setting changed', async () => {
  project.worktree = { mode: 'off' }
  const first = chat()
  expect(await startNewChat(first)).toEqual(plain)
  project.worktree = { mode: 'on' }
  expect(await startNewChat(first)).toMatchObject({ worktree: made })
  await startNewChat({ ...first, workingDir: '/w/acme/api' })
  expect(created()).toHaveLength(2)
})

it('says so while the worktree is being made, and not longer', async () => {
  let ready = (_: unknown) => {}
  create = () => new Promise((resolve) => (ready = resolve))
  const first = chat()
  const start = startNewChat(first)
  await vi.waitFor(() => expect(isMakingWorktree(first.id)).toBe(true))
  ready(made)
  await start
  expect(isMakingWorktree(first.id)).toBe(false)
  create = () => Promise.reject(new Error('disk full'))
  const other = chat()
  await expect(startNewChat(other)).rejects.toThrow('disk full')
  expect(isMakingWorktree(other.id)).toBe(false)
})

it('does not need the projects on a harness without the setting', async () => {
  settings = {}
  const answer = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) => {
    if (id === 'harness::projects::list') throw new Error('cannot be read')
    return answer?.(id, payload)
  })
  expect(await startNewChat(chat())).toEqual(plain)
})

it('leaves every other chat in its folder', async () => {
  for (const other of [
    chat({ draft: false }),
    chat({ parentId: 'c-parent' }),
    chat({ keepFolder: true }),
    chat({ workingDir: null, noProject: true }),
  ]) {
    expect(await startNewChat(other)).toBeNull()
  }
  expect(created()).toHaveLength(0)
})

it('waits for the folder a new chat gets, and never starts without one', async () => {
  mocks.prefill = '/w/acme'
  await startNewChat(chat({ workingDir: null }))
  expect(created()[0][1]).toMatchObject({ path: '/w/acme' })
  mocks.prefill = null
  await expect(startNewChat(chat({ workingDir: null }))).rejects.toThrow(
    /no folder/,
  )
  // Without worktrees that is a chat without a folder, as before.
  settings = {}
  expect(await startNewChat(chat({ workingDir: null }))).toEqual({
    folder: null,
    worktree: null,
  })
})

it('fails, and tries again, on anything but a folder that can have none', async () => {
  create = () => Promise.reject({ code: 'S216', message: 'dubious ownership' })
  const first = chat()
  await expect(startNewChat(first)).rejects.toMatchObject({ code: 'S216' })
  create = async () => made
  expect(await startNewChat(first)).toMatchObject({ worktree: made })
})

it('says why a chat works in the folder itself, also in a plain folder', async () => {
  create = () =>
    Promise.reject({ code: 'S223', message: '/w is not in a git repository' })
  // The setting asked for one, and nobody picked it for this chat.
  expect(await startNewChat(chat())).toEqual({
    ...plain,
    notice:
      'this chat works in the folder itself, without a worktree: /w is not in a git repository.',
  })
  create = () =>
    Promise.reject({
      code: 'S223',
      message: 'the repository has no commit yet',
    })
  expect((await startNewChat(chat()))?.notice).toMatch(
    /without a worktree: the repository has no commit yet\.$/,
  )
})

it('tells a worker that is away from one that is too old', async () => {
  mocks.functions = [...HARNESS, 'shell::exec']
  const old = await startNewChat(chat())
  expect(old).toMatchObject(plain)
  expect(old?.notice).toContain('too old')
  mocks.functions = HARNESS
  await expect(startNewChat(chat())).rejects.toThrow(/IDE worker is not there/)
  mocks.functions = []
  await expect(startNewChat(chat())).rejects.toThrow(/harness is not there/)
  // A harness without the settings: as before.
  mocks.functions = ['harness::send']
  expect(await startNewChat(chat())).toEqual(plain)
})

it('lets one send start a chat, and Stop end the wait', async () => {
  const heard = vi.fn()
  const off = onChatStarts(heard)
  const begun = beginChatStart('c-x')
  expect(beginChatStart('c-x')).toBeNull()
  expect(isChatStarting('c-x')).toBe(true)
  expect(stopChatStart('c-x')).toBe(true)
  expect(await begun?.stopped).toBe('stopped')
  begun?.end()
  expect(isChatStarting('c-x')).toBe(false)
  expect(stopChatStart('c-x')).toBe(false)
  expect(heard).toHaveBeenCalledTimes(2)
  off()
})

it('says so when the harness can no longer do what was picked', async () => {
  settings = {}
  expect(await startNewChat(chat())).toEqual(plain)
  expect(await startNewChat(chat({ pickedWorktree: false }))).toEqual(plain)
  expect((await startNewChat(chat({ pickedWorktree: true })))?.notice).toMatch(
    /without a worktree: the harness is too old for one\.$/,
  )
  expect(created()).toHaveLength(0)
})

it('waits for a harness that is coming up, and takes an old one as it is', async () => {
  mocks.functions = ['harness::send', CREATE]
  expect(await startNewChat(chat())).toEqual(plain)
  setChatCapabilitiesForTests({ chatSettings: true })
  await expect(startNewChat(chat())).rejects.toThrow('still starting')
  setChatCapabilitiesForTests(null)
  expect(created()).toHaveLength(0)
})

it('does what was picked for the chat, whatever the settings say', async () => {
  project.worktree = { mode: 'on' }
  expect(await startNewChat(chat({ pickedWorktree: false }))).toEqual(plain)
  expect(created()).toHaveLength(0)
  project.worktree = { mode: 'off' }
  const picked = chat({ pickedWorktree: true })
  expect(await startNewChat(picked)).toMatchObject({ worktree: made })
  // Stopped, and picked again the other way.
  expect(await startNewChat({ ...picked, pickedWorktree: false })).toEqual(
    plain,
  )
})

it('makes none for a chat that was stopped before its worktree was begun', async () => {
  mocks.functions.push('shell::worktree::setup::get')
  const first = chat()
  const begun = beginChatStart(first.id)
  const start = startNewChat(first)
  stopChatStart(first.id)
  begun?.end()
  await expect(start).rejects.toThrow('stopped')
  expect(created()).toHaveLength(0)
})

it('leaves the next send alone when the stopped one was slower', async () => {
  const first = chat()
  // Only the first start's look at the projects takes its time.
  let list = () => {}
  const answer = mocks.call.getMockImplementation()
  let slow = true
  mocks.call.mockImplementation(async (id, payload) => {
    if (id === 'harness::projects::list' && slow) {
      slow = false
      await new Promise<void>((resolve) => (list = resolve))
    }
    return answer?.(id, payload)
  })
  const one = beginChatStart(first.id)
  const stopped = startNewChat(first)
  await vi.waitFor(() => expect(slow).toBe(false))
  stopChatStart(first.id)
  one?.end()
  mocks.functions.push('shell::worktree::setup::get')
  let shell = () => {}
  const now = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) => {
    if ((payload as { prefix?: string })?.prefix === 'shell::')
      await new Promise<void>((resolve) => (shell = resolve))
    // As far as it gets here: nobody told it to stop.
    if (id === CREATE) throw { code: 'S223', message: 'no commit yet' }
    return now?.(id, payload)
  })
  const two = beginChatStart(first.id)
  const next = startNewChat(first)
  await vi.waitFor(() =>
    expect(mocks.call).toHaveBeenLastCalledWith(
      'engine::functions::list',
      expect.objectContaining({ prefix: 'shell::' }),
    ),
  )
  list()
  await new Promise((resolve) => setTimeout(resolve))
  shell()
  expect((await next)?.notice).toContain('no commit yet')
  await stopped
  two?.end()
})
