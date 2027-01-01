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
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  api,
  ask,
  askForDialog,
  becomeReady,
  button,
  chatNow,
  choose,
  composerOf,
  draft,
  editChat,
  field,
  files,
  heading,
  later,
  lit,
  mount,
  notice,
  press,
  project,
  setUpWorld,
  showChat,
  spies,
  storeSetting,
  tearDownWorld,
  texts,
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

describe('a question that comes before everything is known', () => {
  let foldersRead: () => void
  const slowFolders = () =>
    mocks.readFolders.mockImplementation(
      () =>
        new Promise((resolve) => {
          foldersRead = () => resolve([])
        }),
    )

  it('waits for the projects', async () => {
    await mount(null)
    await ask()
    expect(field()).toBeNull()
    await later(() => seedChatProjectsForTests([web, api]))
    expect(field()).not.toBeNull()
  })

  it('waits for the abilities', async () => {
    setChatCapabilitiesForTests({ loaded: false })
    await mount([web, api])
    await ask()
    expect(field()).toBeNull()
    await later(() => {
      setChatCapabilitiesForTests({ projects: true, folders: true })
      seedChatProjectsForTests([web, api], 2)
    })
    expect(field()).not.toBeNull()
  })

  it('waits for the setting, and does not ask if that says never', async () => {
    await mount([web, api], { setting: null })
    await ask()
    expect(field()).toBeNull()
    await later(() => storeSetting('last'))
    expect(field()).toBeNull()
    await later(() => storeSetting('ask'))
    // Decided: it does not come back later.
    expect(field()).toBeNull()
  })

  it('waits for the IDE worker', async () => {
    await mount([web, api], { ready: false })
    await ask()
    expect(field()).toBeNull()
    await becomeReady()
    expect(field()).not.toBeNull()
  })

  it('waits for the saved folders', async () => {
    slowFolders()
    await mount([web, api])
    await ask()
    expect(field()).toBeNull()
    await later(() => foldersRead())
    expect(heading()).toBe('Last used')
  })

  it.each([
    ['writes', () => void texts.set('chat', 'hello')],
    [
      'attaches something',
      () => void files.set('chat', [{ id: 'a' } as never]),
    ],
    ['sends', () => editChat({ messages: [{ role: 'user' } as never] })],
    ['goes to another chat', () => showChat('other')],
    [
      'opens something else',
      () => {
        const dialog = document.body.appendChild(document.createElement('div'))
        dialog.setAttribute('role', 'dialog')
      },
    ],
    [
      'types elsewhere',
      () => document.body.appendChild(document.createElement('input')).focus(),
    ],
  ])('is let go once the person %s', async (_name, busy) => {
    slowFolders()
    await mount([web, api])
    await ask()
    await busy()
    await later(() => foldersRead())
    expect(field()).toBeNull()
    await showChat('chat')
    expect(field()).toBeNull()
  })

  const touch = (at: Element, type: 'pointerdown' | 'keydown') =>
    at.dispatchEvent(new Event(type, { bubbles: true }))
  const intoFrame = () => {
    document.body.appendChild(document.createElement('iframe')).focus()
    window.dispatchEvent(new Event('blur'))
  }

  it.each([
    ['clicks somewhere', () => touch(document.body, 'pointerdown')],
    ['presses a key somewhere', () => touch(document.body, 'keydown')],
    [
      "types in another chat's composer",
      () => touch(composerOf('other'), 'keydown'),
    ],
    [
      "clicks a button of this chat's composer",
      () =>
        touch(composerOf('chat').nextElementSibling as Element, 'pointerdown'),
    ],
    [
      'clicks into what is written here already',
      () => {
        texts.set('chat', 'before')
        touch(composerOf('chat'), 'pointerdown')
        texts.delete('chat')
      },
    ],
    ['clicks into a frame', intoFrame],
  ])('is let go for good once the person %s', async (_name, busy) => {
    slowFolders()
    await mount([web, api])
    await ask()
    await later(busy)
    // Whatever it was is over: only the moment itself counts.
    ;(document.activeElement as HTMLElement | null)?.blur()
    await later(() => foldersRead())
    expect(field()).toBeNull()
  })

  it.each([
    [
      'a composer of another chat has the caret',
      () => composerOf('other').focus(),
    ],
    [
      'the pane shows another page',
      () => document.querySelector('[data-pane]')?.setAttribute('inert', ''),
    ],
    [
      'the pane is hidden',
      () => {
        const pane = document.querySelector('[data-pane]')
        if (pane) Object.assign(pane, { checkVisibility: () => false })
      },
    ],
  ])('does not open while %s', async (_name, busy) => {
    slowFolders()
    await mount([web, api])
    await ask()
    busy()
    await later(() => foldersRead())
    expect(field()).toBeNull()
  })

  it.each([
    ['a folder', { workingDir: '/w/web', workingDirPrefilled: undefined }],
    ['"No project"', { workingDir: null, noProject: true }],
  ])('is let go when %s is picked by hand', async (_name, change) => {
    slowFolders()
    await mount([web, api])
    await ask()
    await editChat(change)
    await later(() => foldersRead())
    expect(field()).toBeNull()
  })

  it('stays for a click in the empty composer and a folder filled in', async () => {
    slowFolders()
    await mount([web, api], { chat: draft({ workingDir: null }) })
    const composer = composerOf('chat')
    await ask()
    composer.focus()
    await later(() => {
      touch(composer, 'pointerdown')
      touch(composer, 'keydown')
    })
    await editChat({ workingDir: '/w/api', workingDirPrefilled: true })
    await later(() => foldersRead())
    expect(field()).not.toBeNull()
  })

  it('is let go after three seconds', async () => {
    const setTimer = vi.spyOn(window, 'setTimeout')
    slowFolders()
    await mount([web, api])
    await ask()
    const letGo = setTimer.mock.calls.find(([, ms]) => ms === 3_000)?.[0]
    setTimer.mockRestore()
    await act(async () => (letGo as () => void)())
    await later(() => foldersRead())
    expect(field()).toBeNull()
  })

  it('does not hold up the quick dialog', async () => {
    slowFolders()
    await mount([web, api])
    expect(await askForDialog()).toBe(false)
  })
})

describe('without a "last used"', () => {
  it('marks where the chat is when the folders cannot be read, and reads again', async () => {
    mocks.readFolders.mockRejectedValue(new Error('no'))
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    expect(heading()).toBe('This chat')
    expect(lit()).toBe('web')
    await press('Escape')
    expect(spies.onWorkingDir).not.toHaveBeenCalled()
    mocks.readFolders.mockResolvedValue([])
    await ask()
    expect(heading()).toBe('Last used')
    expect(lit()).toBe('api')
  })

  it('says none when no folder was ever used', async () => {
    mocks.folders = []
    await mount([web, api], { chat: draft({ workingDir: null }) })
    await ask()
    expect(heading()).toBe('Projects')
    await press('Escape')
    expect(chatNow()?.workingDir).toBeNull()
  })
})

describe('a pick that goes wrong', () => {
  const gone = { ok: false, error: 'gone', code: 'S211' }
  const ok = (path: string) => ({ ok: true, path })
  const pickWeb = async (projects = [web, api]) => {
    await mount(projects)
    await ask()
    await choose('web')
  }
  const deleteWeb = () => act(async () => seedChatProjectsForTests([api], 2))

  it('says that the project was deleted', async () => {
    await pickWeb()
    await deleteWeb()
    expect(notice()).toContain('The project “web” was deleted.')
    expect(notice()).toContain('This chat keeps the folder /w/web')
    expect(chatNow()?.workingDir).toBe('/w/web')
  })

  it('promises no folder that a clone never made', async () => {
    const clone = {
      id: 'c1',
      url: '',
      path: '/w/web',
      state: 'failed',
      revision: 1,
      heard_at: 1,
      started_at: 1,
    }
    await pickWeb([{ ...web, clone }, api])
    await deleteWeb()
    expect(notice()).toContain('Its folder may not be there')
    expect(notice()).not.toContain('keeps the folder')
  })

  it('says it only on that chat, and not once its folder was changed by hand', async () => {
    await pickWeb()
    await deleteWeb()
    await showChat('other')
    expect(notice()).toBeUndefined()
    await showChat('chat')
    expect(notice()).toBeDefined()
    await editChat({ workingDir: '/w/api' })
    expect(notice()).toBeUndefined()
    await editChat({ workingDir: '/w/web' })
    expect(notice()).toBeUndefined()
  })

  it('says nothing about a project the chat has left by hand', async () => {
    await pickWeb()
    await editChat({ workingDir: '/w/api' })
    await deleteWeb()
    expect(notice()).toBeUndefined()
  })

  it.each([
    ['one project is left', 'ask' as const],
    ['the setting says never', 'last' as const],
  ])('opens the list from the notice, even if %s', async (_name, setting) => {
    await pickWeb()
    await deleteWeb()
    await later(() => storeSetting(setting))
    await act(async () => button('Choose a project')?.click())
    expect(field()).not.toBeNull()
  })

  it("goes on in the project's second folder, and says so", async () => {
    mocks.validate.mockImplementation(async (dir: string) =>
      dir === '/w/web' ? gone : ok(dir),
    )
    await pickWeb([project('web', '/w/web', '/w/web-docs'), api])
    expect(chatNow()?.workingDir).toBe('/w/web-docs')
    expect(notice()).toContain('The folder /w/web is gone.')
    expect(notice()).toContain(
      'This chat now works in /w/web-docs, the next folder of “web”.',
    )
  })

  it('says that no folder of it is there', async () => {
    mocks.validate.mockResolvedValue(gone)
    await pickWeb()
    expect(notice()).toContain('The folder of “web” is gone.')
  })

  it('does not act on an answer that comes too late', async () => {
    let answer: (result: unknown) => void = () => {}
    mocks.validate.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    await pickWeb()
    await editChat({ workingDir: '/w/notes' })
    await act(async () => answer(ok('/real/web')))
    expect(chatNow()?.workingDir).toBe('/w/notes')
    expect(notice()).toBeUndefined()
  })

  it('stays in the project behind a link, until the folder is changed by hand', async () => {
    mocks.validate.mockResolvedValue(ok('/real/web'))
    await pickWeb()
    expect(chatNow()).toMatchObject({
      workingDir: '/real/web',
      projectId: 'web',
    })
    await editChat({ workingDir: '/w/api' })
    expect(chatNow()?.projectId).toBe('api')
  })
})
