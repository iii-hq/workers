// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  phone: false,
  folders: [] as { path: string; name: string; last_used_at: number }[],
  readFolders: vi.fn<() => Promise<unknown>>(),
  validate: vi.fn(),
}))
vi.mock('@/hooks/use-media-query', async (original) => ({
  ...(await original<typeof import('@/hooks/use-media-query')>()),
  useMediaQuery: () => mocks.phone,
}))
vi.mock('@/lib/backend/folders', () => ({
  cachedSavedFolders: () => mocks.folders,
  listSavedFolders: mocks.readFolders,
}))
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<typeof import('@/lib/working-dir')>()),
  validateWorkspaceDir: mocks.validate,
}))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))

import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { beginChatStart } from '@/lib/chat-start'
import {
  api,
  ask,
  chatNow,
  choose,
  clickOutside,
  draft,
  editChat,
  field,
  heading,
  mount,
  paste,
  press,
  rows,
  setUpWorld,
  spies,
  tearDownWorld,
  type,
  web,
} from './ask-project-test-world'

beforeEach(() => {
  setUpWorld()
  mocks.phone = false
  mocks.folders = [
    { path: '/w/api', name: 'api', last_used_at: 9 },
    { path: '/w/notes', name: 'notes', last_used_at: 3 },
  ]
  mocks.readFolders.mockReset().mockResolvedValue([])
  mocks.validate.mockReset().mockImplementation(async (path: string) => ({
    ok: true,
    path,
  }))
})
afterEach(tearDownWorld)

const starting: (() => void)[] = []
const start = () => {
  const begun = beginChatStart('chat')
  if (begun) starting.push(begun.end)
}
afterEach(() => {
  for (const end of starting.splice(0)) end()
})

describe('a chat that is already starting', () => {
  it('is not asked about', async () => {
    await mount([web, api])
    start()
    await ask()
    expect(field()).toBeNull()
  })

  it.each([
    ['a pick', () => choose('web')],
    ['Escape', () => press('Escape')],
  ])('keeps its project on %s, and gets what was pasted', async (_n, close) => {
    const chat = draft()
    await mount([web, api], { chat })
    await ask()
    await paste('one more thing')
    start()
    await close()
    expect(field()).toBeNull()
    expect(chatNow()).toBe(chat)
    expect(spies.inserted).toHaveBeenCalledWith(
      expect.objectContaining({ text: 'one more thing' }),
    )
  })

  it('is left alone by a folder check that ends now', async () => {
    let answer: (result: unknown) => void = () => {}
    mocks.validate.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    await mount([web, api])
    await ask()
    await choose('web')
    start()
    await act(async () => answer({ ok: true, path: '/real/web' }))
    expect(chatNow()?.workingDir).toBe('/w/web')
  })
})

describe("a chat that goes on in another chat's folder", () => {
  const goesOn = (workingDir = '/w/web.chat-1') =>
    draft({
      workingDir,
      workingDirPrefilled: undefined,
      keepFolder: true,
      projectId: 'web',
    })

  it.each([
    ['Escape', () => press('Escape')],
    ['a click outside', clickOutside],
    ['the marked row', () => press('Enter')],
  ])('stays in it on %s', async (_name, close) => {
    const chat = goesOn()
    await mount([web, api], { chat })
    await ask()
    expect(heading()).toBe('This chat')
    await close()
    expect(field()).toBeNull()
    expect(chatNow()).toBe(chat)
  })

  it.each(['/w/web.chat-1', '/w/web'])(
    'starts afresh in the same project from %s',
    async (dir) => {
      await mount([web, api], { chat: goesOn(dir) })
      await ask()
      // The first is where the chat is, the second a fresh start.
      expect(rows()).toEqual([
        'web',
        'api',
        'web',
        'notes',
        'No project',
        'Add project',
      ])
      await act(async () =>
        document
          .querySelectorAll<HTMLElement>('[role="option"]')
          .item(2)
          .click(),
      )
      expect(spies.onWorkingDir).toHaveBeenCalledWith('chat', '/w/web')
      expect(chatNow()).toMatchObject({
        workingDir: '/w/web',
        projectId: 'web',
      })
      expect(chatNow()?.keepFolder).toBeUndefined()
    },
  )

  const lines = () =>
    [...document.querySelectorAll('[role="option"]')].map((option) => {
      const [name, line] = option.querySelectorAll(':scope > span > span')
      const path = line?.querySelector('[data-middle-truncate]')
      return [
        name?.textContent,
        path ? line.firstElementChild?.textContent : undefined,
        path?.getAttribute('title') ?? line?.textContent,
      ]
    })
  const both = [
    ['web', 'Keep working in ', '/w/web.chat-1'],
    ['web', 'Start fresh from ', '/w/web'],
  ]

  it('says what each of the two rows means, and only while there are two', async () => {
    await mount([web, api], { chat: goesOn() })
    await ask()
    expect(lines().filter(([, words]) => words)).toEqual(both)
    expect(document.body.textContent).toContain('Keep web')
    await act(async () => seedChatProjectsForTests([api], 2))
    expect(lines()[0]).toEqual(['web.chat-1', undefined, '/w/web.chat-1'])
    expect(lines().some(([, words]) => words)).toBe(false)
  })

  it('cuts the path and never the words', async () => {
    mocks.phone = true
    await mount([web, api], { chat: goesOn() })
    await ask()
    const paths = document.querySelectorAll('[data-middle-truncate]')
    expect(paths).toHaveLength(2)
    for (const path of paths)
      expect(path.previousElementSibling?.className).toContain('shrink-0')
  })

  it.each(['web', '/w/web', 'w web'])(
    'finds both by "%s", the kept one first, so Enter stays',
    async (query) => {
      const chat = goesOn()
      await mount([web, api], { chat })
      await ask()
      await type(query)
      expect(lines().slice(0, 2)).toEqual(both)
      await press('Enter')
      expect(chatNow()).toBe(chat)
    },
  )

  it('finds the kept folder by its own name alone', async () => {
    await mount([web, api], { chat: goesOn() })
    await ask()
    await type('chat-1')
    expect(rows()).toEqual(['web', 'No project', 'Add project'])
    await press('Enter')
    expect(chatNow()?.keepFolder).toBe(true)
  })

  it('starts afresh in another project, or in none', async () => {
    await mount([web, api], { chat: goesOn() })
    await ask()
    await choose('api')
    expect(chatNow()).toMatchObject({ workingDir: '/w/api', projectId: 'api' })
    expect(chatNow()?.keepFolder).toBeUndefined()
    await editChat(goesOn())
    await ask()
    await choose('No project')
    expect(chatNow()).toMatchObject({ workingDir: null, noProject: true })
    expect(chatNow()?.keepFolder).toBeUndefined()
  })
})

it('keeps a message brought back after a reload in the project it was for', async () => {
  // As the store gives it back: "filled in" is not among what was held.
  const chat = draft({ workingDir: '/w/web', workingDirPrefilled: undefined })
  await mount([web, api], { chat })
  await ask()
  await press('Escape')
  expect(chatNow()).toBe(chat)
})

it('stays in its project when a worktree is picked by hand', async () => {
  mocks.validate.mockResolvedValue({ ok: true, path: '/real/web' })
  await mount([web, api])
  await ask()
  await choose('web')
  await editChat({ workingDir: '/trees/web-1', keepFolder: true })
  expect(chatNow()?.projectId).toBe('web')
})
