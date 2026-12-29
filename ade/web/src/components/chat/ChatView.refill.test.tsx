// @vitest-environment jsdom
import { $createTextNode, $getRoot, type LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { ComposerMayFocus } from '@/lib/chat-windows-context'
import { refillComposers } from '@/lib/composer-refill'
import type { Attachment, Conversation } from '@/types/chat'

/**
 * The real composer, filled from a draft another window may write too: what
 * it makes of the draft is no change of the person's, and must not go back.
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: null,
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [],
  createdAt: 1,
  updatedAt: 2,
}
const file = (id: string): Attachment => ({
  id,
  attachmentId: id,
  name: `${id}.csv`,
  size: 3,
  type: 'text/csv',
})
let draft: { text: string; files: Attachment[] }
let reported: string[]
let root: Root

const settle = () =>
  act(async () => new Promise((resolve) => setTimeout(resolve, 20)))
const surface = () =>
  document.querySelector('[contenteditable="true"]') as HTMLElement & {
    __lexicalEditor: LexicalEditor
  }
const inEditor = async (change: () => void) => {
  await act(async () => surface().__lexicalEditor.update(change))
  await settle()
}
const moveCaret = async () => {
  await inEditor(() => void $getRoot().selectStart())
  await inEditor(() => void $getRoot().selectEnd())
}
const typeAtTheEnd = (text: string) =>
  inEditor(() => {
    $getRoot()
      .selectEnd()
      .insertNodes([$createTextNode(text)])
  })
const refill = async () => {
  await act(async () => refillComposers(chat.id))
  await settle()
}

async function open(text: string, ...files: string[]) {
  draft = { text, files: files.map(file) }
  await draw()
}
async function draw(mayFocus = true) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ComposerMayFocus value={mayFocus}>
          <ChatView
            conversation={chat}
            backend={{ id: 'mock' } as unknown as ChatBackend}
            modelOptions={[]}
            catalogLoading={false}
            onUpdateModel={noop}
            onUpdateThinkingLevel={noop}
            onUpdateWorkingDir={noop}
            onAppendMessage={noop}
            onPatchMessage={noop}
            onCompactConversation={noop}
          />
        </ComposerMayFocus>
      </TooltipProvider>,
    ),
  )
  await settle()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  reported = []
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draft.text || undefined,
    setDraftText: (_id: string, text: string) => {
      reported.push(text)
      draft.text = text
    },
    getDraftAttachments: () => draft.files,
    setDraftAttachments: (_id: string, next: Attachment[]) => {
      draft.files = next
    },
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('a composer filled from a draft', () => {
  it.each([
    ['with a file', 'hello', ['one']],
    ['with two files', 'hello', ['one', 'two']],
    ['that is a fence without its end', '```js', []],
    ['with a list', '- one\n- two', []],
    ['of words', 'hello', []],
  ])(
    'says nothing when only the caret moves: %s',
    async (_what, text, files) => {
      await open(text, ...files)
      await moveCaret()
      expect(reported).toEqual([])
    },
  )

  it('says what is typed, once', async () => {
    await open('hello')
    await typeAtTheEnd(' you')
    await moveCaret()
    expect(reported).toEqual(['hello you'])
  })

  it('says it too when the words come back that it once had', async () => {
    await open('hello')
    await inEditor(() => {
      $getRoot().clear()
    })
    await inEditor(() => {
      $getRoot().selectEnd().insertText('hello')
    })
    expect(reported).toEqual(['', 'hello'])
  })

  it('has no more spaces each time it is filled and written in', async () => {
    await open('hello', 'one', 'two')
    const spaces = []
    for (const more of [' a', ' b', ' c']) {
      await typeAtTheEnd(more)
      spaces.push(/^ */.exec(draft.text)?.[0].length)
      await refill()
    }
    expect(draft.text.trim()).toBe('hello a b c')
    expect(new Set(spaces).size).toBe(1)
  })
})

describe('filling it again', () => {
  it('is left out for a composer that shows the words already', async () => {
    await open('hello')
    const before = surface()
    await act(async () => refillComposers(chat.id, 'hello'))
    expect(surface()).toBe(before)
    await typeAtTheEnd(' you')
    await act(async () => refillComposers(chat.id, 'hello you'))
    expect(surface()).toBe(before)
    draft.text = 'something else'
    await act(async () => refillComposers(chat.id, draft.text))
    expect(surface()).not.toBe(before)
    expect(surface().textContent).toBe('something else')
  })
})

it.each([
  ['takes the caret when its chat is opened', true],
  ['leaves it alone when its chat came back by itself', false],
])('a composer %s', async (_what, mayFocus) => {
  // A desktop, where opening a chat puts the caret in it.
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: true }),
  )
  draft = { text: 'hello', files: [] }
  await draw(mayFocus)
  expect(document.activeElement === surface()).toBe(mayFocus)
})
