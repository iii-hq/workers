// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { NO_PROJECT } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  activateWorkingDir: vi.fn(),
  moveToProject: vi.fn(async () => {}),
  defaultWorkingDir: '/home/default' as string | null | Promise<string>,
  picked: '/work/other',
  shell: true,
  ensureSession: undefined as undefined | (() => Promise<void>),
  focus: vi.fn(),
  restorable: null as string | null,
  restore:
    vi.fn<
      (
        dir: string,
      ) => Promise<{ folder: string; branch: string; note?: string } | null>
    >(),
  composerWorkingDir: undefined as string | null | undefined,
  composerModel: undefined as string | null | undefined,
  composerStop: undefined as undefined | (() => void),
  composerSubmit: undefined as
    | undefined
    | ((payload: { text: string; attachments: [] }) => Promise<void>),
  // The backend's own signature, so the tests can read what was sent.
  stream: vi.fn<ChatBackend['stream']>(async function* () {}),
  setDraftText: vi.fn(),
  setDraftAttachments: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
// Shell present, so the composer's project chip and the open-time
// reconcile are live, as in the real app.
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: mocks.setDraftText,
    setDraftAttachments: mocks.setDraftAttachments,
    moveToProject: mocks.moveToProject,
    ensureSession: mocks.ensureSession,
    shellAvailable: mocks.shell,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: mocks.activateWorkingDir,
  fetchDefaultWorkingDir: async () => mocks.defaultWorkingDir,
}))
vi.mock('@/lib/worktree-restore', () => ({
  restorableBranch: async () => mocks.restorable,
  restoreWorktree: mocks.restore,
}))
vi.mock('@/lib/composer-insert', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  requestComposerFocus: mocks.focus,
}))
vi.mock('./OpenFolderPicker', () => ({
  OpenFolderPicker: (props: { onAdded: (path: string) => void }) => (
    <button type="button" onClick={() => props.onAdded(mocks.picked)}>
      other
    </button>
  ),
}))
vi.mock('./Composer', () => ({
  Composer: (props: {
    workingDir?: string | null
    model?: string | null
    onSubmit?: typeof mocks.composerSubmit
    onStop?: () => void
  }) => {
    mocks.composerStop = props.onStop
    mocks.composerWorkingDir = props.workingDir
    mocks.composerModel = props.model
    mocks.composerSubmit = props.onSubmit
    return <textarea />
  },
}))

vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => <div />,
}))

import { ChatView } from './ChatView'

const WORKTREE = '/work/project/.wt/kan-8'

function conversation(parentId?: string): Conversation {
  return {
    id: parentId ? 'child' : 'root',
    title: 'KAN-8 · case against',
    model: 'anthropic::claude',
    workingDir: WORKTREE,
    parentId,
    hydrated: true,
    started: true,
    messages: [],
    createdAt: 1,
    updatedAt: 2,
  }
}

let root: Root
let host: HTMLDivElement
const onUpdateWorkingDir = vi.fn()
const onAppendMessage = vi.fn()

async function open(
  session: Conversation,
  modelOptions = [{ id: 'anthropic::claude', label: 'Claude' }],
  side?: ComponentProps<typeof ChatView>['side'],
) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={session}
          backend={
            { id: 'real', stream: mocks.stream } as unknown as ChatBackend
          }
          modelOptions={modelOptions}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={onUpdateWorkingDir}
          onAppendMessage={onAppendMessage}
          onPatchMessage={noop}
          onCompactConversation={noop}
          side={side}
        />
      </TooltipProvider>,
    )
  })
  // Let the activation promise settle.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  mocks.call.mockReset().mockResolvedValue(null)
  mocks.moveToProject.mockReset().mockResolvedValue()
  mocks.defaultWorkingDir = '/home/default'
  mocks.shell = true
  mocks.restorable = null
  mocks.restore.mockReset().mockResolvedValue(null)
  mocks.ensureSession = undefined
  mocks.picked = '/work/other'
  mocks.focus.mockClear()
  setChatCapabilitiesForTests({ projects: true })
  // The run's worktree is gone: activation would fall back to the default.
  mocks.activateWorkingDir
    .mockReset()
    .mockResolvedValue({ status: 'recovered', path: '/home/default' })
  mocks.composerWorkingDir = undefined
  mocks.composerModel = undefined
  mocks.composerSubmit = undefined
  mocks.stream.mockClear()
  onUpdateWorkingDir.mockReset()
  onAppendMessage.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
})

it('shows a sub-agent its own project and never moves it when the folder is gone', async () => {
  await open(conversation('parent'))
  expect(mocks.composerWorkingDir).toBe(WORKTREE)
  expect(mocks.activateWorkingDir).not.toHaveBeenCalled()
  expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  expect(onAppendMessage).not.toHaveBeenCalled()
})

it('gives a new chat whose folder is gone the default one', async () => {
  await open({ ...conversation(), draft: true, started: undefined })
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'hello', attachments: [] })
  })
  expect(onUpdateWorkingDir).toHaveBeenCalledWith('root', '/home/default')
  expect(notice()).toBeNull()
  // And says so, before the message.
  expect(onAppendMessage.mock.calls[0]?.[1]).toMatchObject({
    kind: 'working-dir',
    scope: { path: '/home/default', previousPath: WORKTREE },
  })
})

// The first message creates the session. From then on the chat counts as
// started, and its folder is looked at as one while the message is on its way.
it('starts a new chat in the default folder, also when it has started meanwhile', async () => {
  let created = () => {}
  mocks.ensureSession = () =>
    new Promise((resolve) => {
      created = resolve
    })
  const answers: (() => void)[] = []
  mocks.activateWorkingDir.mockImplementation(
    () =>
      new Promise((resolve) => {
        answers.push(() =>
          resolve({ status: 'recovered', path: '/home/default' }),
        )
      }),
  )
  await open({ ...conversation(), draft: true, started: undefined })
  let sent: Promise<void> | undefined
  await act(async () => {
    sent = mocks.composerSubmit?.({ text: 'hello', attachments: [] })
  })
  await open(conversation())
  expect(answers).toHaveLength(1)
  await act(async () => created())
  await act(async () => {
    for (const answer of answers) answer()
    await sent
  })
  expect(mocks.stream).toHaveBeenCalledTimes(1)
  expect(mocks.stream.mock.calls[0]?.[2]).toMatchObject({
    workingDir: '/home/default',
  })
  expect(onUpdateWorkingDir).toHaveBeenCalledWith('root', '/home/default')
  await open({ ...conversation(), workingDir: '/home/default' })
  expect(notice()).toBeNull()
})

it('asks for a new chat too when there is no default folder', async () => {
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'recovered',
    path: null,
  })
  await open({ ...conversation(), draft: true, started: undefined })
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'hello', attachments: [] })
  })
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('root', 'hello')
  expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  expect(notice()?.textContent).toContain('Choose folder')
})

it('sends no first message into a folder it knows is gone', async () => {
  let created = () => {}
  mocks.ensureSession = () =>
    new Promise((resolve) => {
      created = resolve
    })
  await open({ ...conversation(), draft: true, started: undefined })
  let sent: Promise<void> | undefined
  await act(async () => {
    sent = mocks.composerSubmit?.({ text: 'hello', attachments: [] })
  })
  // The started chat's check finds out, and the message's own gets no answer.
  await open(conversation())
  expect(notice()).not.toBeNull()
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'unavailable',
    path: WORKTREE,
  })
  await act(async () => {
    created()
    await sent
  })
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('root', 'hello')
})

const notice = () => host.querySelector('[data-missing-folder]')
const press = (label: string) =>
  act(async () => {
    ;[...host.querySelectorAll('button')]
      .find((button) => button.textContent === label)
      ?.click()
    await new Promise((resolve) => setTimeout(resolve, 0))
  })

describe('a chat whose folder is gone', () => {
  it('stays where it is and sends nothing until somebody says where', async () => {
    await open(conversation())
    expect(mocks.activateWorkingDir).toHaveBeenCalledWith(WORKTREE)
    expect(notice()?.textContent).toContain(WORKTREE)
    await act(async () => {
      await mocks.composerSubmit?.({ text: 'continue', attachments: [] })
    })
    expect(mocks.stream).not.toHaveBeenCalled()
    expect(mocks.setDraftText).toHaveBeenCalledWith('root', 'continue')
    expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  })

  const send = (text: string) =>
    act(async () => {
      await mocks.composerSubmit?.({ text, attachments: [] })
    })
  const back = () =>
    mocks.activateWorkingDir.mockResolvedValue({
      status: 'valid',
      path: WORKTREE,
    })

  it('goes on once the folder is back, by itself at the next message too', async () => {
    await open(conversation())
    await press('Check again')
    expect(notice()).not.toBeNull()
    expect(mocks.focus).not.toHaveBeenCalled()
    back()
    await send('continue')
    expect(mocks.stream.mock.calls[0]?.[2]).toMatchObject({
      workingDir: WORKTREE,
    })
    expect(notice()).toBeNull()
    expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  })

  it('goes away when a check finds the folder, and the cursor is in the message', async () => {
    await open(conversation())
    back()
    await press('Check again')
    expect(notice()).toBeNull()
    expect(mocks.focus).toHaveBeenCalled()
  })

  it('still sends nothing when nobody can look any more', async () => {
    await open(conversation())
    mocks.activateWorkingDir.mockResolvedValue({
      status: 'unavailable',
      path: WORKTREE,
    })
    await send('continue')
    mocks.shell = false
    await open(conversation())
    expect(notice()).not.toBeNull()
    await send('continue')
    expect(mocks.stream).not.toHaveBeenCalled()
  })

  /** The worker makes it again, as long as somebody asks. */
  const cleanedUp = (folder = WORKTREE) => {
    mocks.restorable = 'chat-8'
    mocks.restore.mockImplementation(async () => {
      if (folder === WORKTREE) back()
      return { folder, branch: 'chat-8', note: 'A hook failed.' }
    })
  }

  it('brings a cleaned-up worktree back at the next message, and only then', async () => {
    cleanedUp()
    await open(conversation())
    expect(notice()?.textContent).toContain('brings it back, on branch chat-8')
    expect(mocks.restore).not.toHaveBeenCalled()
    await send('continue')
    expect(mocks.stream.mock.calls[0]?.[2]).toMatchObject({
      workingDir: WORKTREE,
    })
    expect(notice()).toBeNull()
    expect(onUpdateWorkingDir).not.toHaveBeenCalled()
    const said = JSON.stringify(onAppendMessage.mock.calls)
    expect(said).toContain('A hook failed.')
  })

  it('brings it back when asked to, in the worktree itself without its subfolder', async () => {
    cleanedUp('/work/project/.wt')
    await open(conversation())
    await press('Bring it back')
    expect(onUpdateWorkingDir).toHaveBeenCalledWith('root', '/work/project/.wt')
    expect(mocks.focus).toHaveBeenCalled()
  })

  // Prevents: a chat that says its worktree is back in the folder somebody picked
  // while git still made it.
  it('stays in a folder picked while the worktree is made', async () => {
    cleanedUp()
    let made: (value: { folder: string; branch: string }) => void = () => {}
    mocks.restore.mockReturnValue(
      new Promise((resolve) => {
        made = resolve
      }),
    )
    await open(conversation())
    await press('Bring it back')
    await press('Choose folder')
    await press('other')
    // As the page hands the picked folder back.
    await open({ ...conversation(), workingDir: '/work/other' })
    await act(async () => {
      made({ folder: WORKTREE, branch: 'chat-8' })
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(onUpdateWorkingDir.mock.calls).toEqual([['root', '/work/other']])
    const said = JSON.stringify(onAppendMessage.mock.calls)
    expect(said).toContain(
      `the worktree is back: ${WORKTREE}, on branch chat-8`,
    )
    expect(said).toContain('goes on in /work/other, as you chose')
  })

  it('sends nothing when it does not come back, and says why', async () => {
    cleanedUp()
    mocks.restore.mockRejectedValue(new Error('its branch is elsewhere'))
    await open(conversation())
    await send('continue')
    expect(mocks.stream).not.toHaveBeenCalled()
    expect(mocks.setDraftText).toHaveBeenCalledWith('root', 'continue')
    const said = JSON.stringify(onAppendMessage.mock.calls)
    expect(said).toContain('its branch is elsewhere')
    expect(notice()).not.toBeNull()
  })

  it('goes on in the folder somebody picks', async () => {
    await open(conversation())
    await press('Choose folder')
    await press('other')
    expect(onUpdateWorkingDir).toHaveBeenCalledWith('root', '/work/other')
    expect(mocks.moveToProject).not.toHaveBeenCalled()
    expect(mocks.focus).toHaveBeenCalled()
  })

  it('leaves its project and takes the default folder when asked to', async () => {
    await open(conversation())
    await press('Go on without a project')
    expect(mocks.moveToProject).toHaveBeenCalledWith('root', 'none')
    expect(onUpdateWorkingDir).toHaveBeenCalledWith('root', '/home/default')
  })

  it('goes on in the same folder when somebody made it again', async () => {
    mocks.picked = WORKTREE
    await open(conversation())
    await press('Choose folder')
    back()
    await press('other')
    expect(notice()).toBeNull()
  })

  it('believes no older check once the folder was picked again', async () => {
    let answer = (_: object) => {}
    mocks.picked = WORKTREE
    await open(conversation())
    mocks.activateWorkingDir.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await press('Check again')
    await press('Choose folder')
    await press('other')
    expect(notice()).toBeNull()
    await act(async () =>
      answer({ status: 'recovered', path: '/home/default' }),
    )
    expect(notice()).toBeNull()
  })

  describe('while it leaves its project', () => {
    let settle: { done: () => void; fail: (error: Error) => void }
    beforeEach(async () => {
      mocks.moveToProject.mockReturnValue(
        new Promise<void>((done, fail) => {
          settle = { done, fail }
        }),
      )
      await open(conversation())
      await press('Go on without a project')
    })
    const said = () => JSON.stringify(onAppendMessage.mock.calls.at(-1)?.[1])

    it('takes no second press, which would find the project gone', async () => {
      await open({ ...conversation(), projectId: NO_PROJECT })
      await press('Go on without a project')
      await act(async () => settle.fail(new Error('no answer')))
      expect(mocks.moveToProject).toHaveBeenCalledTimes(1)
      expect(onUpdateWorkingDir).not.toHaveBeenCalled()
      expect(said()).toContain('no answer')
    })

    it('keeps its folder when that is back, and says so', async () => {
      back()
      await press('Check again')
      await act(async () => settle.done())
      expect(onUpdateWorkingDir).not.toHaveBeenCalled()
      expect(said()).toContain('it is there again')
    })

    it('keeps its folder when a turn began there, and says so', async () => {
      await open({ ...conversation(), status: 'working' })
      await act(async () => settle.done())
      expect(onUpdateWorkingDir).not.toHaveBeenCalled()
      expect(said()).toContain('a turn is running there')
    })
  })

  it('stays in the same folder when that is picked while it leaves its project', async () => {
    let done = () => {}
    mocks.moveToProject.mockReturnValue(
      new Promise<void>((resolve) => {
        done = resolve
      }),
    )
    mocks.picked = WORKTREE
    await open(conversation())
    // The list is open before the buttons go off.
    await press('Choose folder')
    await press('Go on without a project')
    await press('other')
    await act(async () => done())
    expect(onUpdateWorkingDir.mock.calls).toEqual([['root', WORKTREE]])
    const said = JSON.stringify(onAppendMessage.mock.calls.at(-1)?.[1])
    expect(said).toContain('chosen meanwhile')
  })

  it('takes no folder from a list that was open when a turn began', async () => {
    await open(conversation())
    await press('Choose folder')
    await open({ ...conversation(), status: 'working' })
    await press('other')
    expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  })

  it('stays in its project when a folder was picked meanwhile', async () => {
    let answer = (_path: string) => {}
    mocks.defaultWorkingDir = new Promise<string>((resolve) => {
      answer = resolve
    })
    await open(conversation())
    await press('Go on without a project')
    await press('Choose folder')
    await press('other')
    await open({ ...conversation(), workingDir: '/work/other' })
    await act(async () => answer('/home/default'))
    expect(onUpdateWorkingDir.mock.calls).toEqual([['root', '/work/other']])
    expect(mocks.moveToProject).not.toHaveBeenCalled()
  })

  it('stays when there is no default folder, or it cannot leave its project', async () => {
    const said = () => JSON.stringify(onAppendMessage.mock.calls.at(-1)?.[1])
    await open(conversation())
    // Without a folder in the message, the harness goes on in the last one.
    mocks.defaultWorkingDir = null
    await press('Go on without a project')
    expect(said()).toContain('no default folder')
    expect(mocks.moveToProject).not.toHaveBeenCalled()
    mocks.defaultWorkingDir = '/home/default'
    mocks.moveToProject.mockRejectedValue(new Error('no answer'))
    await press('Go on without a project')
    expect(said()).toContain('no answer')
    expect(onUpdateWorkingDir).not.toHaveBeenCalled()
    expect(notice()).not.toBeNull()
  })

  it('takes no other folder while a turn runs in this one', async () => {
    const off = () =>
      [...(notice()?.querySelectorAll('button') ?? [])]
        .filter((button) => button.disabled)
        .map((button) => button.textContent)
    await open(conversation())
    expect(off()).toEqual([])
    await open({ ...conversation(), status: 'working' })
    expect(off()).toEqual(['Choose folder', 'Go on without a project'])
    // Stopped, it still works there until it has ended.
    await act(async () => mocks.composerStop?.())
    expect(off()).toEqual(['Choose folder', 'Go on without a project'])
    await open({ ...conversation(), status: 'idle' })
    expect(off()).toEqual([])
  })

  it('offers a side chat no other folder: the harness holds it to its own', async () => {
    await open(conversation(), undefined, {
      since: 0,
      empty: null,
      locked: { label: 'Claude', model: 'anthropic::claude' },
    })
    const buttons = [...(notice()?.querySelectorAll('button') ?? [])]
    expect(buttons.map((b) => b.textContent)).toEqual(['Check again'])
  })

  it('says nothing while the check has no answer', async () => {
    // A worker outage is not a missing folder.
    mocks.activateWorkingDir.mockResolvedValue({
      status: 'unavailable',
      path: WORKTREE,
    })
    await open(conversation())
    expect(notice()).toBeNull()
  })
})

it('shows a profile plain router model as its catalog entry', async () => {
  // Agent profiles may name `claude-opus-5-5` rather than a catalog key; the
  // picker only selects catalog ids, so it read "Choose model".
  await open({ ...conversation('parent'), model: 'claude-opus-5-5' }, [
    { id: 'anthropic::claude-opus-5-5', label: 'Opus 5.5' },
  ])
  expect(mocks.composerModel).toBe('anthropic::claude-opus-5-5')
})

it('does not send a sub-agent whose folder is gone; it asks for a folder', async () => {
  await open(conversation('parent'))
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'continue', attachments: [] })
  })
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(onUpdateWorkingDir).not.toHaveBeenCalled()
  const said = onAppendMessage.mock.calls.at(-1)?.[1] as { content: string }
  expect(said.content).toContain(WORKTREE)
  expect(notice()?.textContent).toContain('Choose folder')
  // The text is not lost: it goes back into the composer.
  expect(mocks.setDraftText).toHaveBeenCalledWith('child', 'continue')
})

it('sends a sub-agent whose folder still exists, in that folder', async () => {
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'valid',
    path: WORKTREE,
  })
  await open(conversation('parent'))
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'continue', attachments: [] })
  })
  expect(mocks.stream).toHaveBeenCalledTimes(1)
  expect(mocks.stream.mock.calls[0]?.[2]).toMatchObject({
    workingDir: WORKTREE,
  })
})

it('sends a profile plain router model as its catalog key', async () => {
  // The backend guesses a provider for ids that are not catalog keys
  // (`claude…` → anthropic), which failed `claude-code/…` profile models.
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'valid',
    path: WORKTREE,
  })
  await open(
    { ...conversation('parent'), model: 'claude-code/claude-haiku-5-5' },
    [{ id: 'claude-code::claude-code/claude-haiku-5-5', label: 'Haiku 5.5' }],
  )
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'pong?', attachments: [] })
  })
  expect(mocks.stream.mock.calls[0]?.[1]).toBe(
    'claude-code::claude-code/claude-haiku-5-5',
  )
})

it('does not send a sub-agent whose folder is gone even when no fallback resolves', async () => {
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'unavailable',
    path: WORKTREE,
    missing: true,
  })
  await open(conversation('parent'))
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'continue', attachments: [] })
  })
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.setDraftText).toHaveBeenCalledWith('child', 'continue')
})

it('still sends a sub-agent when the folder check itself is unavailable', async () => {
  // A worker outage is not a missing folder: the saved scope stands.
  mocks.activateWorkingDir.mockResolvedValue({
    status: 'unavailable',
    path: WORKTREE,
  })
  await open(conversation('parent'))
  await act(async () => {
    await mocks.composerSubmit?.({ text: 'continue', attachments: [] })
  })
  expect(mocks.stream).toHaveBeenCalledTimes(1)
  expect(mocks.stream.mock.calls[0]?.[2]).toMatchObject({
    workingDir: WORKTREE,
  })
})
