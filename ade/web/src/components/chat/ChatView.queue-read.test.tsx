// @vitest-environment jsdom
import { $getRoot, $getSelection, type LexicalEditor } from 'lexical'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { Message } from '@/types/chat'
import type { PageCommand } from '@/types/injectable-ui'

/**
 * The console's reading of the harness's queue breaks off, and the person
 * presses Stop. The tests answer or refuse each read themselves.
 */

const mocks = vi.hoisted(() => ({
  draft: '',
  /** What a page that is loaded now would find in the composer. */
  saved: '',
  saveDraftNow: vi.fn(),
  connection: 'connected',
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: mocks.connection,
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => mocks.draft,
    setDraftText: (_id: string, text: string) => {
      mocks.draft = text
    },
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    saveDraftNow: mocks.saveDraftNow,
    settleUnsentMessage: () => {},
  }),
}))
vi.mock('./MessageList', async (importOriginal) => {
  const { SteerMark } = await import('./steer-mark')
  return {
    ...(await importOriginal<object>()),
    MessageList: ({ queue }: { queue?: ReactNode }) => (
      <>
        {queue}
        <SteerMark messageId="m1" />
      </>
    ),
  }
})

import { reloadReady } from '@/lib/reload-hold'
import { ChatView } from './ChatView'
import { loadEditorText } from './LexicalShell'
import { testClock } from './test-clock'

type Rows = { id: string; text: string; plain?: boolean }[]
/** A message of its own in each test: one taken back never queues again. */
let PLUMS: Rows[number]
let count = 0

let root: Root
let host: HTMLDivElement
let said: Message[]
/** Every read of the queue still waiting for its answer, oldest first. */
let reads: { answer: (rows: Rows) => void; fail: () => void }[]
let ring: () => void
let commands: readonly PageCommand[]
let connected: (() => Promise<void>) | undefined
const stream = vi.fn(async function* () {})
const listQueued = vi.fn()
const queueMessage = vi.fn()
const removeQueued = vi.fn()
const abortRun = vi.fn()

// Another test's Stop is long ago.
const clock = testClock()
beforeEach(() => {
  clock.later(60_000)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  mocks.draft = ''
  mocks.saved = ''
  mocks.saveDraftNow
    .mockReset()
    .mockImplementation(async (_id: string, next?: { text: string }) => {
      mocks.saved = next?.text ?? mocks.draft
      return true
    })
  PLUMS = { id: `e_idem_${++count}`, text: 'And the plums' }
  said = []
  mocks.connection = 'connected'
  connected = undefined
  reads = []
  listQueued.mockReset().mockImplementation(
    () =>
      new Promise<Rows>((resolve, reject) => {
        reads.push({
          answer: resolve,
          fail: () => reject(new Error('connection lost')),
        })
      }),
  )
  queueMessage.mockReset().mockResolvedValue(undefined)
  removeQueued.mockReset().mockResolvedValue(true)
  abortRun.mockReset().mockResolvedValue(undefined)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

const noop = () => {}
const onQueuedMessage = (_id: string, listener: () => void) => {
  ring = listener
  return noop
}
/** The chat, once per view on screen. */
async function open(
  draft = '',
  views = ['a'],
  status: 'working' | 'idle' = 'working',
) {
  mocks.draft = draft
  await act(async () =>
    root.render(
      <TooltipProvider>
        {views.map((view) => (
          <ChatView
            key={view}
            conversation={{
              id: 's-1',
              title: 'Chat',
              model: 'openai::gpt-6-astra',
              started: true,
              hydrated: true,
              status,
              messages: [],
              createdAt: 1,
              updatedAt: 2,
            }}
            backend={
              {
                id: 'mock',
                queueMessage,
                hasMessage: async () => undefined,
                connected,
                stream,
                listQueued,
                removeQueued,
                abortRun,
                onQueuedMessage,
              } as unknown as ChatBackend
            }
            modelOptions={[{ id: 'openai::gpt-6-astra', label: 'Astra' }]}
            catalogLoading={false}
            commands={{
              register: (rows) => {
                if (rows.some((row) => row.id === 'stop')) commands = rows
                return noop
              },
            }}
            onUpdateModel={noop}
            onUpdateThinkingLevel={noop}
            onUpdateWorkingDir={noop}
            onAppendMessage={(_id, message) => said.push(message)}
            onPatchMessage={noop}
            onCompactConversation={noop}
          />
        ))}
      </TooltipProvider>,
    ),
  )
}

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const pass = (ms = 0) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
const read = async (how: 'fail' | Rows) => {
  const next = reads.shift()
  if (!next) throw new Error('the queue is not being read')
  await act(async () => (how === 'fail' ? next.fail() : next.answer(how)))
  await pass()
}
const stop = async () => {
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.click(),
  )
  await pass()
}
const pressStop = () =>
  act(async () => {
    for (const { id, run, enabled } of commands)
      if (id === 'stop' && enabled?.() !== false) run?.()
  })
const cameBack = () => {
  expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', PLUMS.id)
  expect(mocks.draft).toBe(PLUMS.text)
  expect(said.map((m) => ('content' in m ? m.content : ''))).toEqual([
    'Your queued message was not sent. It is back in the composer.',
  ])
  expect(removeQueued.mock.invocationCallOrder[0]).toBeLessThan(
    abortRun.mock.invocationCallOrder[0],
  )
}

it('Stop reads the queue first when the last reading broke off', async () => {
  await open()
  await read([])
  await act(async () => ring())
  await read('fail')
  await stop()
  expect(abortRun).not.toHaveBeenCalled()
  await read([PLUMS])
  cameBack()
})

it('a reading that broke off is made again', async () => {
  await open()
  await read('fail')
  await pass(1_000)
  await read('fail')
  await pass(2_000)
  await read([PLUMS])
  expect(host.textContent).toContain(PLUMS.text)
  await pass(60_000)
  expect(reads).toEqual([])
  await stop()
  cameBack()
})

it('an answer from before a newer reading does not replace it', async () => {
  await open()
  await act(async () => ring())
  const [old, fresh] = reads.splice(0)
  await act(async () => fresh.answer([PLUMS]))
  await act(async () => old.answer([]))
  await pass()
  expect(host.textContent).toContain(PLUMS.text)
})

it('a page that goes away in the middle of a Stop has the message', async () => {
  let save = () => {}
  mocks.saveDraftNow.mockImplementationOnce(
    (_id: string, next: { text: string }) =>
      new Promise<boolean>((resolve) => {
        save = () => {
          mocks.saved = next.text
          resolve(true)
        }
      }),
  )
  const queue = new Set([PLUMS.id])
  let answer = (_removed: boolean) => {}
  removeQueued.mockImplementation((_chat: string, id: string) => {
    queue.delete(id)
    return new Promise((resolve) => {
      answer = resolve
    })
  })
  await open('And the pears')
  await read([PLUMS])
  await pressStop()
  await pass()
  // Not saved yet: it still waits in the queue.
  expect(queue.size).toBe(1)
  await act(async () => save())
  await pass()
  // Out of the queue, and not in the composer yet.
  expect(queue.size).toBe(0)
  expect(mocks.draft).toBe('And the pears')
  expect(mocks.saved).toBe('And the plums\n\nAnd the pears')
  await act(async () => answer(true))
  await pass()
  expect(mocks.draft).toBe('And the plums\n\nAnd the pears')
  expect(mocks.saved).toBe(mocks.draft)
})

it('a message that had gone to the agent does not stay in the draft', async () => {
  removeQueued.mockResolvedValue(false)
  await open('And the pears')
  await read([PLUMS])
  await pressStop()
  await pass()
  expect(mocks.saveDraftNow).toHaveBeenCalledTimes(2)
  expect(mocks.saved).toBe('And the pears')
})

it('a draft that cannot be saved does not keep the Stop from going out', async () => {
  let end = (_saved: boolean) => {}
  mocks.saveDraftNow.mockReturnValue(
    new Promise((resolve) => {
      end = resolve
    }),
  )
  await open()
  await read([PLUMS])
  await stop()
  expect(abortRun).not.toHaveBeenCalled()
  await pass(2_000)
  cameBack()
  await act(async () => end(true))
})

it('a reload waits until the draft is saved, however often that takes', async () => {
  const saved = [false, false, false, true]
  mocks.saveDraftNow.mockImplementation(async () => saved.shift())
  await open()
  await read([PLUMS])
  await stop()
  cameBack()
  const reload = vi.fn()
  await act(async () => void reloadReady().then(reload))
  await pass(900)
  expect(reload).not.toHaveBeenCalled()
  await pass(100)
  expect(reload).toHaveBeenCalledOnce()
  expect(saved).toEqual([])
})

it.each([
  ['a message waits', () => [PLUMS]],
  ['nothing waits', () => []],
])('a reload waits until the harness has the Stop: %s', async (_what, rows) => {
  let stopped = () => {}
  abortRun.mockReturnValue(
    new Promise<void>((resolve) => {
      stopped = resolve
    }),
  )
  await open()
  await read(rows())
  await pressStop()
  await pass()
  expect(abortRun).toHaveBeenCalledOnce()
  const reload = vi.fn()
  await act(async () => void reloadReady().then(reload))
  await pass(1_000)
  expect(reload).not.toHaveBeenCalled()
  await act(async () => stopped())
  expect(reload).toHaveBeenCalledOnce()
})

it('says with the newest reading whether the agent has read a message', async () => {
  const told = (reading: number, state: string) =>
    act(async () => listQueued.mock.calls[reading][1]([{ id: 'm1', state }]))
  const mark = () =>
    host.querySelector('[data-steer-mark]')?.getAttribute('data-steer-mark')
  await open()
  await told(0, 'waiting')
  await read([])
  expect(mark()).toBe('waiting')
  await act(async () => ring())
  await act(async () => ring())
  expect(listQueued).toHaveBeenCalledTimes(3)
  await told(2, 'read')
  await told(1, 'waiting')
  expect(mark()).toBe('read')
})

it('Stop does not read a queue it knows', async () => {
  await open()
  await read([PLUMS])
  listQueued.mockClear()
  await stop()
  expect(listQueued).not.toHaveBeenCalled()
  cameBack()
})

it('Stop takes back what it knows at once, and what it finds then', async () => {
  await open()
  const pears = { id: `${PLUMS.id}-pears`, text: 'The pears' }
  await read([pears])
  await act(async () => ring())
  await read('fail')
  await stop()
  expect(removeQueued.mock.calls).toEqual([['s-1', pears.id]])
  await read([pears, PLUMS])
  expect(removeQueued.mock.calls).toEqual([
    ['s-1', pears.id],
    ['s-1', PLUMS.id],
  ])
  expect(mocks.draft).toBe('The pears\n\nAnd the plums')
  expect(abortRun).toHaveBeenCalledOnce()
})

const enter = async () => {
  await act(async () => {
    host.querySelector('[contenteditable="true"]')?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Enter',
        code: 'Enter',
        keyCode: 13,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  await pass()
}

// With the chat open twice, Stop is pressed in the last box, Enter in the first.
it.each([
  ['in the box Stop was pressed in', ['a'], ['a']],
  ['in the chat opened again meanwhile', ['a'], ['b']],
  ['in the other box of a chat open twice', ['a', 'b'], ['a', 'b']],
])(
  'an Enter waits until the Stop is out: %s',
  async (_where, before, after) => {
    let back: () => void = () => {}
    connected = () =>
      new Promise<void>((resolve) => {
        back = resolve
      })
    await open('No, the pears', before)
    for (const _ of before) await read('fail')
    await pressStop()
    await pass()
    // Escape again: one Stop is enough.
    await pressStop()
    await pass()
    if (after[0] !== before[0]) await open(mocks.draft, after)
    await enter()
    expect(queueMessage).not.toHaveBeenCalled()
    expect(mocks.draft).toBe('No, the pears')

    reads = []
    await act(async () => back())
    await pass()
    // The Stop's own reading and a view's: the queue is empty.
    while (reads.length > 0) await read([])
    await pass()
    expect(abortRun).toHaveBeenCalledOnce()
    expect(queueMessage).toHaveBeenCalledOnce()
    expect(abortRun.mock.invocationCallOrder[0]).toBeLessThan(
      queueMessage.mock.invocationCallOrder[0],
    )
  },
)

it.each(['working', 'idle'] as const)(
  'a second Escape takes back the Enter that waits for the Stop, with the agent %s by then',
  async (by) => {
    let back: () => void = () => {}
    connected = () =>
      new Promise<void>((resolve) => {
        back = resolve
      })
    await open('No, the pears')
    await read('fail')
    await pressStop()
    await pass()
    await enter()
    await open(mocks.draft, ['a'], by)
    await pressStop()
    await pass()
    reads = []
    await act(async () => back())
    await pass()
    while (reads.length > 0) await read([])
    await pass()
    expect(abortRun).toHaveBeenCalledOnce()
    expect(queueMessage).not.toHaveBeenCalled()
    expect(mocks.draft).toBe('No, the pears')
  },
)

it('and the text a page sent meanwhile', async () => {
  let back: () => void = () => {}
  connected = () =>
    new Promise<void>((resolve) => {
      back = resolve
    })
  await open('No, the pears')
  await read('fail')
  await pressStop()
  await pass()
  await act(async () => insertIntoComposer('next step', { submit: true }))
  await pass()
  await pressStop()
  await pass()
  reads = []
  await act(async () => back())
  await pass()
  while (reads.length > 0) await read([])
  await pass()
  expect(queueMessage).not.toHaveBeenCalled()
  expect(mocks.draft).toContain('next step')
})

it('a second Stop of a turn leaves the next turn its own', async () => {
  await open()
  await read([])
  await pressStop()
  await pass()
  while (reads.length > 0) await read([])
  await pass()
  // Out, and the agent works still.
  await pressStop()
  await pass()
  while (reads.length > 0) await read([])
  await pass()
  const before = abortRun.mock.calls.length
  await open(mocks.draft, ['a'], 'idle')
  await pass()
  await open(mocks.draft, ['a'], 'working')
  await pass()
  await pressStop()
  await pass()
  while (reads.length > 0) await read([])
  await pass()
  expect(abortRun.mock.calls.length).toBe(before + 1)
})

it.each([
  ['found during the Stop', false],
  ['known before', true],
])(
  'a Stop leaves a message whose files it does not have in the queue: %s',
  async (_when, known) => {
    const withFiles = [{ ...PLUMS, plain: false }]
    await open()
    await read(known ? withFiles : 'fail')
    await stop()
    if (!known) await read(withFiles)
    expect(removeQueued).not.toHaveBeenCalled()
    expect(mocks.draft).toBe('')
    expect(abortRun).toHaveBeenCalledOnce()
    expect(spoken()).toEqual([expect.stringContaining('could not pause')])
  },
)

it('an Enter waits for the harness to answer the Stop', async () => {
  let stopped: () => void = () => {}
  abortRun.mockReturnValue(
    new Promise<void>((resolve) => {
      stopped = resolve
    }),
  )
  await open('No, the pears')
  await read([])
  await pressStop()
  await pass()
  expect(abortRun).toHaveBeenCalledOnce()
  await enter()
  expect(queueMessage).not.toHaveBeenCalled()
  await act(async () => stopped())
  await pass()
  expect(queueMessage).toHaveBeenCalledOnce()
})

it('a Stop nobody answers does not hold back what is written for good', async () => {
  abortRun.mockReturnValue(new Promise<void>(noop))
  await open('No, the pears')
  await read([])
  await pressStop()
  await enter()
  await pass(29_000)
  expect(queueMessage).not.toHaveBeenCalled()
  await pass(1_000)
  expect(queueMessage).toHaveBeenCalledOnce()
})

it('a Stop pressed while the connection is down waits for the queue until it is back', async () => {
  await open()
  await read([])
  // Known, but from before the break.
  mocks.connection = 'reconnecting'
  await open()
  let back: () => void = () => {}
  connected = () =>
    new Promise<void>((resolve) => {
      back = resolve
    })
  await open()
  expect(reads).toEqual([])
  await stop()
  await pass(60_000)
  // Nothing is asked of an engine that is not there.
  expect(reads).toEqual([])
  expect(abortRun).not.toHaveBeenCalled()
  await act(async () => back())
  await read([PLUMS])
  cameBack()
})

const spoken = () => said.map((m) => ('content' in m ? m.content : ''))

it('nobody can tell where the message is: it is in the box, and the chat says so', async () => {
  await open()
  await read([PLUMS])
  removeQueued.mockRejectedValueOnce(new Error('timed out'))
  await stop()
  expect(mocks.draft).toBe(PLUMS.text)
  expect(spoken()).toEqual([
    expect.stringContaining('could not tell whether your queued message'),
  ])
  expect(abortRun).toHaveBeenCalledOnce()
})

it('it still waited after all: the next Stop takes it out, and it is in the box once', async () => {
  await open()
  await read([PLUMS])
  removeQueued.mockRejectedValueOnce(new Error('timed out'))
  await stop()
  // Another view of the chat, where the turn still runs.
  await open(mocks.draft, ['b'])
  await read([PLUMS])
  await pressStop()
  await pass()
  expect(removeQueued).toHaveBeenCalledTimes(2)
  expect(mocks.draft).toBe(PLUMS.text)
  expect(spoken().at(-1)).toContain('It is back in the composer')
})

it.each([
  ['the same view, which knows the queue', ['a'], 'a', false],
  ['the same view, which has to read the queue', ['a'], 'a', true],
  ['another view of the chat', ['a', 'b'], 'b', false],
])(
  'Remove, then Stop before it has answered, in %s',
  async (_where, views, view, isUnread) => {
    let removed = (_removed: boolean) => {}
    removeQueued.mockImplementation(
      () =>
        new Promise((resolve) => {
          removed = resolve
        }),
    )
    await open('', views)
    for (const _ of views) await read([PLUMS])
    await act(async () =>
      host
        .querySelector<HTMLElement>('[aria-label="Remove from queue"]')
        ?.click(),
    )
    if (isUnread) {
      await act(async () => ring())
      await read('fail')
    }
    await open('', [view])
    await pressStop()
    await pass()
    if (isUnread) await read([PLUMS])
    // Before that the harness would write the message into the chat.
    expect(abortRun).not.toHaveBeenCalled()
    await act(async () => removed(true))
    await pass()
    expect(abortRun).toHaveBeenCalledOnce()
    expect(removeQueued).toHaveBeenCalledOnce()
    expect(mocks.draft).toBe('')
    expect(spoken()).toEqual([])
  },
)

it('a Stop that could not read the queue says so', async () => {
  await open()
  await read('fail')
  await stop()
  await read('fail')
  expect(abortRun).toHaveBeenCalledOnce()
  expect(spoken()).toEqual([
    expect.stringContaining('could not check for queued messages'),
  ])
})

it('Stop does not wait for a queue that never answers', async () => {
  await open()
  await read('fail')
  await stop()
  expect(abortRun).not.toHaveBeenCalled()
  await pass(2_000)
  expect(abortRun).toHaveBeenCalledOnce()
  expect(spoken().join()).toContain('could not check for queued messages')
})

const typeOn = async (text: string) => {
  const { __lexicalEditor } = host.querySelector(
    '[contenteditable="true"]',
  ) as unknown as { __lexicalEditor: LexicalEditor }
  await act(async () =>
    __lexicalEditor.update(() => {
      $getRoot().getLastChild()?.selectEnd()
      $getSelection()?.insertText(text)
    }),
  )
  await pass()
}

it.each([
  ['the chat is opened again before the queue answers', ['a'], ['b']],
  ['the chat is open twice', ['a', 'b'], ['b']],
])(
  'a message Stop takes back shows in every box of the chat: %s',
  async (_when, before, after) => {
    let taken: (removed: boolean) => void = () => {}
    removeQueued.mockReturnValue(
      new Promise<boolean>((resolve) => {
        taken = resolve
      }),
    )
    await open('', before)
    for (const _ of before) await read([PLUMS])
    await stop()
    if (before.length === 1) await open('', after)
    await act(async () => taken(true))
    await pass()
    // Only the other view is left, and somebody writes on in it.
    if (before.length > 1) await open(mocks.draft, after)
    await typeOn('!')
    expect(mocks.draft).toBe('And the plums!')
  },
)

it('after a click on Stop the caret goes back to the box', async () => {
  // A desktop, where a new composer takes the caret.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: /hover|pointer/.test(query),
    addEventListener: noop,
    removeEventListener: noop,
  }))
  await open()
  await read([PLUMS])
  host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.focus()
  await stop()
  expect(host.textContent).toContain(PLUMS.text)
  expect(document.activeElement).toBe(
    host.querySelector('[contenteditable="true"]'),
  )
})

it.each(['another box', 'a button of the chat'])(
  'a message Stop takes back leaves the caret on %s',
  async (where) => {
    // A desktop, where a new composer takes the caret.
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: /hover|pointer/.test(query),
      addEventListener: noop,
      removeEventListener: noop,
    }))
    await open()
    await read([PLUMS])
    let taken: (removed: boolean) => void = () => {}
    removeQueued.mockReturnValue(
      new Promise<boolean>((resolve) => {
        taken = resolve
      }),
    )
    await stop()
    const elsewhere =
      where === 'another box'
        ? document.body.appendChild(document.createElement('input'))
        : [...host.querySelectorAll('button')].find(
            (button) => !button.closest('.composer-shell'),
          )
    if (!elsewhere) throw new Error('the chat has no button of its own')
    elsewhere.focus()
    await act(async () => taken(true))
    await pass()
    expect(host.textContent).toContain(PLUMS.text)
    expect(document.activeElement).toBe(elsewhere)
    if (where === 'another box') elsewhere.remove()
  },
)

it.each([
  ['its copy deleted, it comes back once', ''],
  ['its copy still there, it does not come twice', 'And the plums'],
])(
  'the break hits a send and the reading of the queue: %s',
  async (_what, left) => {
    queueMessage.mockRejectedValueOnce(new Error('connection lost'))
    await open(PLUMS.text)
    await read([])
    await act(async () =>
      host.querySelector<HTMLElement>('[aria-label="queue message"]')?.click(),
    )
    await pass()
    const { messageId } = queueMessage.mock.calls[0][2]
    const row = { ...PLUMS, id: `e_idem_${messageId}` }
    expect(mocks.draft).toBe(PLUMS.text)
    await act(async () => ring())
    await read('fail')

    const { __lexicalEditor } = host.querySelector(
      '[contenteditable="true"]',
    ) as unknown as { __lexicalEditor: LexicalEditor }
    await act(async () => loadEditorText(__lexicalEditor, left))
    await pass()
    expect(mocks.draft).toBe(left)
    // Escape: with a copy in the composer its button sends, it does not stop.
    await act(async () => {
      for (const command of commands) if (command.id === 'stop') command.run?.()
    })
    await pass()
    await read([row])
    expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', row.id)
    expect(mocks.draft).toBe(PLUMS.text)
    expect(said.map((m) => ('content' in m ? m.content : '')).at(-1)).toBe(
      'Your queued message was not sent. It is back in the composer.',
    )
  },
)
