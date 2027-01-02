// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { EMPTY_UPLOAD } from '@/lib/attachments/store'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import { setConnectionGone } from '@/lib/engine-return'
import type { Attachment, Conversation, Message } from '@/types/chat'

/**
 * Whoever presses Enter and walks away finds the message sent, or reads why
 * it was not. Driven through the composer the chat really mounts.
 */

const mocks = vi.hoisted(() => ({
  activateWorkingDir: vi.fn(),
  getTurnStatus: vi.fn(),
  uploadAttachments: vi.fn(),
  withBytes: vi.fn(),
  draft: { text: undefined, attachments: undefined } as {
    text?: string
    attachments?: unknown[]
  },
  switchModel: async (_model: string): Promise<unknown> => null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/backend/harness-send', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getTurnStatus: mocks.getTurnStatus,
}))
// Shell present, so the chat checks its folder whenever a turn has ended.
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx,
}))
vi.mock('@/lib/attachments/store', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  uploadAttachments: mocks.uploadAttachments,
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: mocks.activateWorkingDir,
}))
vi.mock('@/lib/unsent-files', async (importOriginal) => {
  const real = await importOriginal<typeof import('@/lib/unsent-files')>()
  return {
    ...real,
    withBytes: async (chat: string, files: Attachment[]) =>
      (await mocks.withBytes(chat, files)) ?? real.withBytes(chat, files),
  }
})
// The real switch; the test asks for it as the picker would.
vi.mock('./use-model-switch', async (importOriginal) => {
  const real = await importOriginal<typeof import('./use-model-switch')>()
  return {
    ...real,
    useModelSwitch: (options: Parameters<typeof real.useModelSwitch>[0]) => {
      const it = real.useModelSwitch(options)
      mocks.switchModel = it.request
      return it
    },
  }
})
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'
import { loadEditorText } from './LexicalShell'

const ctx = {
  conversations: [],
  connectionState: 'connected',
  harnessStatus: {
    present: true,
    loading: false,
    installing: false,
    error: null,
  },
  getDraftText: () => mocks.draft.text,
  setDraftText: (_id: string, text: string) => {
    mocks.draft.text = text
  },
  getDraftAttachments: () => mocks.draft.attachments,
  setDraftAttachments: (_id: string, attachments: Attachment[]) => {
    mocks.draft.attachments = attachments
  },
  saveDraftNow: async () => true,
  settleUnsentMessage: () => {},
  draftSettled: async () => {},
  shellAvailable: true,
  worktreeAvailable: false,
  memoryAvailable: false,
  approvalGateAvailable: false,
}

const FOLDER = '/work/project'
const valid = { status: 'valid', path: FOLDER }
const MODEL = 'anthropic::claude'
const working: Conversation = {
  id: 'root',
  title: 'Fix the parser',
  model: MODEL,
  workingDir: FOLDER,
  status: 'working',
  hydrated: true,
  started: true,
  messages: [{ id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}
const done: Conversation = { ...working, status: 'done' }
const plan: Attachment = {
  id: 'a1',
  name: 'plan.txt',
  size: 4,
  type: 'text/plain',
  file: new File(['plan'], 'plan.txt', { type: 'text/plain' }),
}

let root: Root
let host: HTMLDivElement
let said: Message[]
const stream = vi.fn<ChatBackend['stream']>(async function* () {})
const preview = vi.fn()
const updateModel = vi.fn()
const OTHER = 'anthropic::other'

async function show(
  conversation: Conversation,
  backend: Partial<ChatBackend> = {},
) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          key={conversation.id}
          conversation={conversation}
          backend={
            {
              id: 'real',
              stream,
              previewModelSwitch: preview,
              ...backend,
            } as unknown as ChatBackend
          }
          modelOptions={[
            { id: MODEL, label: 'Claude' },
            { id: OTHER, label: 'Other' },
          ]}
          catalogLoading={false}
          onUpdateModel={updateModel}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={(_id, message) => said.push(message)}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })

const editor = () => {
  const element = host.querySelector<HTMLElement>('[contenteditable="true"]')
  if (!element) throw new Error('the chat shows no editor')
  return element
}
const pressEnter = async () => {
  await act(async () => {
    editor().dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Enter',
        code: 'Enter',
        keyCode: 13,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  await settle()
}
const sent = () => stream.mock.calls.map(([text]) => text)
const notices = () =>
  said.filter((m) => m.role === 'system').map((m) => m.content)

/** A turn has just ended, and the chat looks whether its folder is there. */
async function turnEnds() {
  let found = () => {}
  await show(working)
  mocks.activateWorkingDir.mockReturnValueOnce(
    new Promise((resolve) => {
      found = () => resolve(valid)
    }),
  )
  await show(done)
  return async () => {
    await act(async () => found())
    await settle()
  }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.activateWorkingDir.mockReset().mockResolvedValue(valid)
  mocks.getTurnStatus.mockReset().mockResolvedValue({ turn_id: 't1' })
  mocks.uploadAttachments.mockReset().mockResolvedValue(EMPTY_UPLOAD)
  mocks.draft = {}
  preview.mockReset().mockResolvedValue({ needsCompaction: false })
  updateModel.mockReset()
  said = []
  stream.mockClear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('an Enter just as a turn ends goes out once the folder is checked', async () => {
  mocks.draft.text = 'And the plums'
  const checked = await turnEnds()
  await pressEnter()
  expect(sent()).toEqual([])
  expect(editor().textContent).toContain('And the plums')
  await checked()
  expect(sent()).toEqual(['And the plums'])
  expect(editor().textContent).not.toContain('And the plums')
})

it('so does a click on the send button', async () => {
  mocks.draft.text = 'And the plums'
  const checked = await turnEnds()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  await checked()
  expect(sent()).toEqual(['And the plums'])
})

it('and a message that is only a file', async () => {
  mocks.draft.attachments = [plan]
  const checked = await turnEnds()
  await pressEnter()
  expect(sent()).toEqual([])
  await checked()
  await vi.waitFor(async () => {
    await settle()
    expect(stream).toHaveBeenCalled()
  })
  expect(stream).toHaveBeenCalledOnce()
  expect(JSON.stringify(stream.mock.calls[0])).toContain('plan.txt')
})

it('words changed meanwhile are theirs to send', async () => {
  mocks.draft.text = 'And the plums'
  const checked = await turnEnds()
  await pressEnter()
  const { __lexicalEditor } = editor() as unknown as {
    __lexicalEditor: LexicalEditor
  }
  await act(async () => loadEditorText(__lexicalEditor, 'And the plums, or'))
  await settle()
  await checked()
  expect(sent()).toEqual([])
})

it('an Enter while an imported chat is looked up goes out after it', async () => {
  let answer = (_status: object) => {}
  mocks.getTurnStatus.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  mocks.draft.text = 'And the plums'
  await show({ ...done, sessionMetadata: { external_source: 'made-up' } })
  await pressEnter()
  expect(sent()).toEqual([])
  await act(async () => answer({ turn_id: 't1' }))
  await settle()
  expect(sent()).toEqual(['And the plums'])
})

/** A switch to another model that is still being checked. */
async function switching() {
  let answer = (_fits: boolean) => {}
  preview.mockReturnValueOnce(
    new Promise((resolve, reject) => {
      answer = (fits) =>
        fits ? resolve({ needsCompaction: false }) : reject(new Error('no'))
    }),
  )
  await act(async () => void mocks.switchModel(OTHER))
  return async (fits: boolean) => {
    await act(async () => answer(fits))
    await settle()
  }
}
const usual = () => host.querySelector('[aria-label="send message"]')

it('an Enter while the model changes goes out once it has', async () => {
  mocks.draft.text = 'And the plums'
  await show(done)
  const answer = await switching()
  await pressEnter()
  expect(sent()).toEqual([])
  await answer(true)
  expect(updateModel).toHaveBeenCalledWith('root', OTHER)
  expect(sent()).toEqual(['And the plums'])
})

it('it stays when the change fails, and the chat says so', async () => {
  mocks.draft.text = 'And the plums'
  await show(done)
  const answer = await switching()
  await pressEnter()
  await answer(false)
  expect(sent()).toEqual([])
  expect(editor().textContent).toContain('And the plums')
  expect(notices().join()).toContain('the switch did not happen')
  // The next one is their own decision.
  await pressEnter()
  expect(sent()).toEqual(['And the plums'])
})

it('a failed change says nothing when nobody sent anything', async () => {
  mocks.draft.text = 'And the plums'
  await show(done)
  const answer = await switching()
  await answer(false)
  expect(notices()).toEqual([])
})

it('the button shows that a message waits', async () => {
  mocks.draft.text = 'And the plums'
  const checked = await turnEnds()
  expect(usual()).not.toBeNull()
  await pressEnter()
  const waits = host.querySelector('[aria-label="waiting to send"]')
  expect(waits?.getAttribute('aria-busy')).toBe('true')
  await checked()
  expect(usual()).not.toBeNull()
})

const imported = { external_source: 'made-up' }

it('it does not wait for what only the person can settle, and says so', async () => {
  let answer = (_status: object | null) => {}
  mocks.getTurnStatus.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  mocks.draft.text = 'And the plums'
  const chat = { ...done, sessionMetadata: imported } as Conversation
  await show({ ...chat, workingDir: undefined })
  await pressEnter()
  // No turn here yet, and no folder: the chat asks for one.
  await act(async () => answer(null))
  await settle()
  expect(sent()).toEqual([])
  expect(notices().join()).toContain('was not sent')
  // Choosing it minutes later sends nothing by itself.
  await show(chat)
  expect(sent()).toEqual([])
  expect(editor().textContent).toContain('And the plums')
})

it('a second message does not overtake one whose file still goes up', async () => {
  mocks.draft.attachments = [plan]
  const queueMessage = vi.fn(async (_text: string) => {})
  // The first one's turn goes on, so the second belongs in its queue.
  const turn = vi.fn(async function* () {
    await new Promise(() => {})
  })
  await show(done, {
    queueMessage,
    stream: turn as unknown as ChatBackend['stream'],
  })
  let stored = () => {}
  mocks.uploadAttachments.mockReturnValueOnce(
    new Promise((resolve) => {
      stored = () => resolve(EMPTY_UPLOAD)
    }),
  )
  const write = (text: string) =>
    act(async () => insertIntoComposer(text, { focus: false }))
  await write('first')
  await pressEnter()
  await write('second')
  await pressEnter()
  expect(mocks.uploadAttachments).toHaveBeenCalledOnce()
  expect(turn).not.toHaveBeenCalled()
  expect(editor().textContent).toContain('second')
  await act(async () => stored())
  // The file is read for the model on the way, which takes as long as it takes.
  await vi.waitFor(async () => {
    await settle()
    expect(queueMessage).toHaveBeenCalled()
  })
  expect(turn).toHaveBeenCalledOnce()
  expect(queueMessage.mock.calls.map(([text]) => text)).toEqual(['second'])
  expect(turn.mock.invocationCallOrder[0]).toBeLessThan(
    queueMessage.mock.invocationCallOrder[0],
  )
})

it('nor does a text a page sends, and typing does not call it off', async () => {
  mocks.draft.attachments = [plan]
  const queueMessage = vi.fn(async (_text: string) => {})
  const turn = vi.fn(async function* () {
    await new Promise(() => {})
  })
  await show(done, {
    queueMessage,
    stream: turn as unknown as ChatBackend['stream'],
  })
  let stored = () => {}
  mocks.uploadAttachments.mockReturnValueOnce(
    new Promise((resolve) => {
      stored = () => resolve(EMPTY_UPLOAD)
    }),
  )
  await act(async () => insertIntoComposer('first', { focus: false }))
  await pressEnter()
  await act(async () => insertIntoComposer('next step', { submit: true }))
  await act(async () => insertIntoComposer('mine', { focus: false }))
  expect(turn).not.toHaveBeenCalled()
  await act(async () => stored())
  await vi.waitFor(async () => {
    await settle()
    expect(queueMessage).toHaveBeenCalled()
  })
  expect(queueMessage.mock.calls.map(([text]) => text)).toEqual(['next step'])
  expect(turn.mock.invocationCallOrder[0]).toBeLessThan(
    queueMessage.mock.invocationCallOrder[0],
  )
  expect(editor().textContent).toBe('mine')
})

it('a Stop puts such a text into the draft instead of sending it', async () => {
  mocks.draft.attachments = [plan]
  const queueMessage = vi.fn(async (_text: string) => {})
  await show(working, { queueMessage, abortRun: async () => {} })
  let stored = () => {}
  mocks.uploadAttachments.mockReturnValueOnce(
    new Promise((resolve) => {
      stored = () => resolve(EMPTY_UPLOAD)
    }),
  )
  await act(async () => insertIntoComposer('first', { focus: false }))
  await pressEnter()
  await act(async () => insertIntoComposer('next step', { submit: true }))
  const stop = host.querySelector<HTMLElement>('[aria-label="stop generating"]')
  expect(stop).not.toBeNull()
  await act(async () => stop?.click())
  await act(async () => stored())
  await settle()
  await settle()
  expect(queueMessage).not.toHaveBeenCalled()
  expect(mocks.draft.text).toContain('next step')
})

// Prevents: a message that goes out late, into a chat where another device has
// sent the same draft meanwhile.
it('a message whose file went up over a break comes back instead of going out', async () => {
  mocks.draft.attachments = [plan]
  let stored = () => {}
  mocks.uploadAttachments.mockReturnValueOnce(
    new Promise((resolve) => {
      stored = () => resolve(EMPTY_UPLOAD)
    }),
  )
  await show(done)
  await act(async () => insertIntoComposer('look at this', { focus: false }))
  await pressEnter()
  expect(mocks.uploadAttachments).toHaveBeenCalledOnce()
  await act(async () => setConnectionGone(true))
  await act(async () => setConnectionGone(false))
  await act(async () => stored())
  await vi.waitFor(async () => {
    await settle()
    expect(notices().join()).toContain('It is back in the composer')
  })
  expect(stream).not.toHaveBeenCalled()
  expect(mocks.draft.text).toContain('look at this')
  expect(mocks.draft.attachments).toHaveLength(1)
})

it('so does one whose file was read back from the browser over a break', async () => {
  const { file, ...name } = plan
  mocks.draft.attachments = [name]
  let readBack = () => {}
  mocks.withBytes.mockReturnValueOnce(
    new Promise((resolve) => {
      readBack = () =>
        resolve({ attachments: [{ ...name, file }], lost: [], unread: false })
    }),
  )
  await show(done)
  await act(async () => insertIntoComposer('look at this', { focus: false }))
  await pressEnter()
  expect(mocks.withBytes).toHaveBeenCalledOnce()
  await act(async () => setConnectionGone(true))
  await act(async () => setConnectionGone(false))
  await act(async () => readBack())
  await vi.waitFor(async () => {
    await settle()
    expect(notices().join()).toContain('It is back in the composer')
  })
  expect(stream).not.toHaveBeenCalled()
  expect(mocks.draft.text).toContain('look at this')
})
