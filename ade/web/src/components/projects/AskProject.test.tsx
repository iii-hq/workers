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

import {
  onPaletteOpenRequest,
  requestPaletteOpen,
} from '@/lib/palette/open-request'
import { loadNewChatNoProject } from '@/lib/storage'
import {
  api,
  ask,
  askForDialog,
  chatNow,
  choose,
  clickOutside,
  draft,
  editChat,
  field,
  files,
  heading,
  later,
  lit,
  mount,
  pageBack,
  paste,
  press,
  project,
  removeChat,
  removeComposer,
  row,
  rows,
  search,
  setUpWorld,
  spies,
  tearDownWorld,
  texts,
  type,
  unmount,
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
afterEach(async () => {
  await tearDownWorld()
  Reflect.deleteProperty(Element.prototype, 'getAnimations')
})

describe('a new chat asks for its project', () => {
  it('marks the last used one; one Enter takes it and the composer has the caret', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    expect(document.activeElement).toBe(field())
    expect(rows()).toEqual(['api', 'web', 'notes', 'No project', 'Add project'])
    expect(heading()).toBe('Last used')
    expect(lit()).toBe('api')
    await press('Enter')
    expect(field()).toBeNull()
    expect(chatNow()).toMatchObject({ workingDir: '/w/api' })
    // Picked now: nothing follows "last used" any more.
    expect(chatNow()?.workingDirPrefilled).toBeUndefined()
    expect(spies.focused).toHaveBeenCalled()
  })

  it.each([
    ['one project', [api]],
    ['no project', []],
  ])('does not ask with %s', async (_name, projects) => {
    await mount(projects)
    await ask()
    expect(field()).toBeNull()
    expect(await askForDialog()).toBe(false)
  })

  it('does not ask when the setting says never', async () => {
    await mount([web, api], { setting: 'last' })
    await ask()
    expect(field()).toBeNull()
  })

  it('searches with the letters typed, and Enter takes the best match', async () => {
    await mount([web, api])
    await ask()
    await type('we')
    expect(rows()).toEqual(['web', 'No project', 'Add project'])
    await press('Enter')
    expect(chatNow()?.workingDir).toBe('/w/web')
  })

  it('takes nothing on Enter when nothing matches', async () => {
    await mount([web, api])
    await ask()
    await type('zzz')
    expect(document.body.textContent).toContain('No matching projects')
    await press('Enter')
    expect(field()?.getAttribute('aria-activedescendant')).toBeNull()
    expect(spies.onNoProject).not.toHaveBeenCalled()
    await press('ArrowDown')
    await press('Enter')
    expect(spies.onNoProject).toHaveBeenCalledWith('chat')
  })

  it('leads to "Add project" for this chat, which stays as it is', async () => {
    const opened = vi.fn()
    const off = onPaletteOpenRequest(opened)
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    await type('zzz')
    await choose('Add project')
    expect(opened).toHaveBeenCalledWith({
      page: 'add-project',
      chatId: 'chat',
      onBack: expect.any(Function),
    })
    expect(field()).toBeNull()
    expect(chatNow()?.workingDir).toBe('/w/web')
    off()
  })

  it('takes the marked one on Escape, whatever was typed', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    await type('no')
    await press('Escape')
    expect(field()).toBeNull()
    expect(chatNow()?.workingDir).toBe('/w/api')
    expect(spies.focused).toHaveBeenCalled()
  })

  it('"No project" only marks the next list', async () => {
    await mount([web, api])
    await ask()
    await choose('No project')
    expect(loadNewChatNoProject()).toBe(true)
    // Another new chat, on the folder used last.
    await editChat(draft({ noProject: undefined }))
    await ask()
    expect(lit()).toBe('No project')
    expect(rows().filter((name) => name === 'No project')).toHaveLength(1)
  })

  it('asks for a folder on a harness without projects', async () => {
    const { setChatCapabilitiesForTests } = await import(
      '@/lib/chat-capabilities'
    )
    setChatCapabilitiesForTests({ projects: false })
    await mount([])
    await ask()
    expect(rows()).toEqual(['api', 'notes', 'No project', 'Add project'])
  })

  it('draws 200 projects and finds one of them', async () => {
    await mount(
      Array.from({ length: 200 }, (_, i) => project(`p${i}`, `/w/p${i}`)),
    )
    await ask()
    expect(rows()).toHaveLength(204)
    await type('p199')
    expect(rows()).toEqual(['p199', 'No project', 'Add project'])
  })
})

describe('a chat whose place somebody chose', () => {
  const chosen = () =>
    draft({ workingDir: '/w/web/src', workingDirPrefilled: undefined })

  it.each([
    ['Escape', () => press('Escape')],
    ['a click outside', clickOutside],
    ['Enter', () => press('Enter')],
  ])('stays there on %s', async (_name, close) => {
    const chat = chosen()
    await mount([web, api], { chat })
    await ask()
    expect(heading()).toBe('This chat')
    expect(rows()).toEqual(['web', 'api', 'notes', 'No project', 'Add project'])
    await close()
    expect(field()).toBeNull()
    expect(chatNow()).toBe(chat)
    expect(spies.onMoveToProject).not.toHaveBeenCalled()
  })

  it('stays there when its own project is found by a search', async () => {
    const chat = chosen()
    await mount([web, api], { chat })
    await ask()
    await type('web')
    await press('Enter')
    expect(chatNow()).toBe(chat)
  })

  it('stays without a project, or in the one it was put in', async () => {
    const none = draft({ workingDir: null, noProject: true })
    await mount([web, api], { chat: none })
    await ask()
    expect(lit()).toBe('No project')
    await press('Escape')
    expect(chatNow()).toBe(none)
    const put = draft({ projectId: 'web', noProject: undefined })
    await editChat(put)
    await ask()
    expect(lit()).toBe('web')
    await press('Escape')
    expect(chatNow()).toMatchObject(put)
  })

  it('moves when another one is picked, out of its old project too', async () => {
    await mount([web, api], { chat: draft({ projectId: 'web' }) })
    await ask()
    await choose('notes')
    expect(chatNow()).toMatchObject({
      workingDir: '/w/notes',
      projectId: 'none',
    })
  })

  it('loses a project that was deleted while the list was open', async () => {
    const { seedChatProjectsForTests } = await import(
      '@/hooks/use-chat-projects'
    )
    await mount([web, api], { chat: draft({ projectId: 'api' }) })
    await ask()
    expect(row('api')?.querySelector('[data-project-color]')).not.toBeNull()
    await act(async () => seedChatProjectsForTests([web], 2))
    // The folder is still there and belongs to no project now.
    expect(row('api')?.querySelector('[data-project-color]')).toBeNull()
    await press('Enter')
    expect(chatNow()).toMatchObject({ workingDir: '/w/api', projectId: 'none' })
  })
})

describe('what is pasted into the list', () => {
  const file = () => new File(['x'], 'shot.png')

  it('goes into the message, not into the search', async () => {
    await mount([web, api])
    await ask()
    const shot = file()
    expect((await paste('a stack trace', shot)).defaultPrevented).toBe(true)
    expect(field()?.value).toBe('')
    expect(document.querySelector('[role="status"]')?.textContent).toContain(
      'goes into your message',
    )
    await press('Enter')
    expect(spies.inserted).toHaveBeenCalledWith(
      expect.objectContaining({ text: 'a stack trace', submit: false }),
    )
    expect(spies.attached).toHaveBeenCalledWith([shot])
  })

  it('goes with the project to the quick dialog', async () => {
    await mount([web, api])
    expect(await askForDialog()).toBe(true)
    const shot = file()
    await paste('a stack trace', shot)
    await choose('web')
    expect(spies.onOpenDialog).toHaveBeenCalledWith({
      workingDir: '/w/web',
      noProject: false,
      text: 'a stack trace',
      files: [shot],
    })
    expect(spies.onWorkingDir).not.toHaveBeenCalled()
  })

  it("goes into this chat's draft while another chat has the composer", async () => {
    removeComposer()
    const { onComposerInsert, registerComposer } = await import(
      '@/lib/composer-insert'
    )
    const other = vi.fn()
    const offs = [
      registerComposer('other', 'other-chat'),
      onComposerInsert(other, 'other'),
    ]
    texts.set('chat', 'before')
    await mount([web, api])
    await ask()
    await paste('a stack trace', file())
    await press('Escape')
    await act(async () => {})
    expect(other).not.toHaveBeenCalled()
    expect(texts.get('chat')).toBe('before\n\na stack trace')
    expect(files.get('chat')).toMatchObject([{ name: 'shot.png' }])
    for (const off of offs) off()
  })

  it('starts another chat when this one is gone', async () => {
    await mount([web, api])
    await ask()
    await paste('a stack trace')
    await removeChat()
    await choose('web')
    expect(spies.onStartAnother).toHaveBeenCalledWith({
      workingDir: '/w/web',
      noProject: false,
      text: 'a stack trace',
      files: [],
    })
  })

  it('is kept when the pane and its composer go away with the list open', async () => {
    await mount([web, api], { composer: true })
    await ask()
    await paste('a stack trace', file())
    await unmount()
    // Not to the composer that is going away as well.
    expect(spies.inserted).not.toHaveBeenCalled()
    expect(texts.get('chat')).toBe('a stack trace')
    expect(files.get('chat')).toMatchObject([{ name: 'shot.png' }])
  })
})

describe('the caret', () => {
  it('is in the composer within the tap on a phone, and no keyboard before', async () => {
    mocks.phone = true
    await mount([web, api])
    await ask()
    expect(
      document.querySelector('[role="dialog"]')?.getAttribute('aria-label'),
    ).toBe('New chat in…')
    expect(document.activeElement).not.toBe(field())
    // But it is in the window, for whoever hears the page.
    expect(document.activeElement?.closest('[role="dialog"]')).not.toBeNull()
    // Enter there does what it does in the field.
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Take api')
    let duringTheTap = 0
    await act(async () => {
      row('web')?.click()
      duringTheTap = spies.focused.mock.calls.length
    })
    expect(duringTheTap).toBe(1)
  })

  it.each([false, true])(
    'stays with what the person clicked right after (phone: %s)',
    async (phone) => {
      mocks.phone = phone
      const opener = document.body.appendChild(document.createElement('button'))
      const other = document.body.appendChild(document.createElement('button'))
      opener.focus()
      await mount([web, api])
      await ask()
      vi.useFakeTimers()
      await press('Enter')
      const before = spies.focused.mock.calls.length
      other.dispatchEvent(new Event('pointerdown', { bubbles: true }))
      other.focus()
      await act(async () => vi.runAllTimers())
      vi.useRealTimers()
      expect(spies.focused).toHaveBeenCalledTimes(before)
      expect(document.activeElement).toBe(other)
    },
  )

  it('is kept by the list while it is open', async () => {
    const composer = document.body.appendChild(document.createElement('div'))
    composer.setAttribute('contenteditable', 'true')
    await mount([web, api])
    await ask()
    const back = vi.spyOn(field() as HTMLInputElement, 'focus')
    await act(async () => {
      field()?.dispatchEvent(
        new FocusEvent('focusout', { bubbles: true, relatedTarget: composer }),
      )
    })
    expect(back).toHaveBeenCalled()
  })
})

describe('one window with the search', () => {
  const dialog = () => document.querySelector('[role="dialog"]')

  it('goes back to the whole palette with Backspace, and the chat stays as it is', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    const window = dialog()
    await type('w')
    await press('Backspace')
    expect(field()).not.toBeNull()
    await type('')
    await press('Backspace')
    expect(field()).toBeNull()
    expect(search()).not.toBeNull()
    expect(document.activeElement).toBe(search())
    // It is the same window all along.
    expect(dialog()).toBe(window)
    expect(spies.onWorkingDir).not.toHaveBeenCalled()
    expect(chatNow()?.workingDir).toBe('/w/web')
  })

  it('does not run through on a key held down', async () => {
    await mount([web, api])
    await ask()
    await press('Backspace', { repeat: true })
    expect(field()).not.toBeNull()
  })

  it('keeps what was pasted on the way back', async () => {
    await mount([web, api])
    await ask()
    await paste('a stack trace')
    await press('Backspace')
    expect(spies.inserted).toHaveBeenCalledWith(
      expect.objectContaining({ text: 'a stack trace' }),
    )
  })

  it('comes back from "Add project" to the list', async () => {
    await mount([web, api])
    await ask()
    const window = dialog()
    await choose('Add project')
    expect(field()).toBeNull()
    await pageBack()
    expect(rows()).toContain('web')
    expect(dialog()).toBe(window)
    await choose('web')
    expect(chatNow()?.workingDir).toBe('/w/web')
    // Answered: neither the page nor the search comes back.
    expect(dialog()).toBeNull()
  })

  it('closes for good, whatever was in the window before', async () => {
    await mount([web, api])
    await act(async () => requestPaletteOpen({ page: 'add-project' }))
    await ask()
    expect(field()).not.toBeNull()
    await press('Escape')
    expect(dialog()).toBeNull()
  })

  it('keeps the caret in the window, also after an earlier answer', async () => {
    await mount([web, api])
    await ask()
    await press('Enter')
    await later(() => {})
    await editChat({ workingDirPrefilled: true })
    spies.focused.mockClear()
    await ask()
    await paste('a stack trace')
    await press('Backspace')
    await later(() => {})
    expect(document.activeElement).toBe(search())
    expect(spies.focused).not.toHaveBeenCalled()
    expect(spies.inserted).toHaveBeenCalledWith(
      expect.objectContaining({ focus: false }),
    )
  })

  it('answers nothing when "Add project" is opened over it by its key', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    expect(lit()).toBe('api')
    await act(async () => requestPaletteOpen({ page: 'add-project' }))
    expect(field()).toBeNull()
    expect(dialog()?.getAttribute('aria-label')).toBe('add-project')
    expect(spies.onWorkingDir).not.toHaveBeenCalled()
  })

  it('goes back to the search when the pane that asked is gone', async () => {
    const opened = vi.fn()
    const off = onPaletteOpenRequest(opened)
    await mount([web, api])
    await ask()
    await choose('Add project')
    const { onBack } = opened.mock.lastCall?.[0] ?? {}
    await unmount()
    expect(onBack()).toBe(false)
    off()
  })

  it('takes a project by its number, "No project" has none', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    expect(rows()).toEqual(['api', 'web', 'notes', 'No project', 'Add project'])
    await press('4', { altKey: true, code: 'Digit4' })
    expect(field()).not.toBeNull()
    await press('2', { altKey: true, code: 'Digit2' })
    expect(field()).toBeNull()
    expect(chatNow()?.workingDir).toBe('/w/web')
  })

  it('leaves the chord with Shift alone, which switches chats in the list', async () => {
    await mount([web, api], { chat: draft({ workingDir: '/w/web' }) })
    await ask()
    await press('2', { altKey: true, shiftKey: true, code: 'Digit2' })
    expect(field()).not.toBeNull()
    expect(chatNow()?.workingDir).toBe('/w/web')
    expect(spies.onWorkingDir).not.toHaveBeenCalled()
  })

  it('finds the ways to add a project, and opens the page there', async () => {
    const opened = vi.fn()
    const off = onPaletteOpenRequest(opened)
    await mount([web, api])
    await ask()
    expect(rows()).not.toContain('Local folder')
    await type('browse')
    expect(rows()).toEqual(['Local folder', 'No project', 'Add project'])
    expect(lit()).toBe('Local folder')
    await press('Enter')
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({
        page: 'add-project',
        source: 'local',
        chatId: 'chat',
      }),
    )
    expect(spies.onNoProject).not.toHaveBeenCalled()
    off()
  })
})
