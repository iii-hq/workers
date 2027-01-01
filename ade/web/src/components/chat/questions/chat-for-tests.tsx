/**
 * A chat with a harness's question store behind it, for the tests of the
 * composer's questions. The test file mocks what the chat reads (`Mocks`).
 */

import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { AskAnswer, AskEntry } from '@/lib/backend/ask-questions'
import type { Attachment, Conversation } from '@/types/chat'
import { ChatView } from '../ChatView'
import { loadEditorText } from '../LexicalShell'
import { reloadDraftsForTests } from './answer-drafts'

export const chat = {
  id: 's-1',
  title: 'Chat',
  model: 'openai::gpt',
  hydrated: true,
  started: true,
  status: 'idle',
  messages: [],
  createdAt: 1,
  updatedAt: 2,
} as Conversation
export const tree = {
  header: 'Tree',
  question: 'Which tree?',
  multiSelect: false,
  freeText: true,
  options: [
    { label: 'Pear', recommended: false },
    { label: 'Plum', recommended: false },
  ],
}
export const place = { ...tree, header: 'Place', question: 'Where?' }
export const ask = (over: Partial<AskEntry> = {}): AskEntry => ({
  questionId: 'q1',
  questions: [tree],
  askedAt: 1,
  phase: 'waiting',
  expired: false,
  kind: 'scope',
  blocks: [],
  keepWorking: false,
  turnId: 't1',
  takesFiles: true,
  waitsOnAgent: false,
  ...over,
})

/** The harness's store, as the chat's backend sees it. */
let store: AskEntry[]
/** Claude Code asks for a permission in the transcript. */
let card = false
export const cardWaits = async (waits: boolean) => {
  card = waits
  await rings()
}
let ring: () => void
export const rings = async () => {
  await act(async () => ring())
  await settled()
}
export const answer = vi.fn()
export const close = vi.fn()
export const settle = (id: string, over: Partial<AskEntry>) => {
  const entry = store.find((each) => each.questionId === id)
  if (entry?.phase !== 'waiting') throw new Error('already answered')
  const closed = { ...entry, phase: 'closed' as const, ...over }
  store = store.map((each) => (each === entry ? closed : each))
  return closed
}
export const extras: Partial<ChatBackend> = {}
/** As the harness does with any message, whatever it says: iii's own agent
 *  takes it for the answer to the question it has open. */
export const messageArrives = () => {
  store = store.map((each) =>
    each.phase === 'waiting' && !each.deliverTo && !each.keepWorking
      ? { ...each, phase: 'closed' as const, outcome: 'answered' }
      : each,
  )
}
export const isOpen = (id: string) =>
  store.find((each) => each.questionId === id)?.phase === 'waiting'
/** Reads of the store stand still until they are let go. */
let held: Promise<void> | null = null
let release = () => {}
export const hold = () => {
  held = new Promise((resolve) => {
    release = resolve
  })
}
export const letGo = async () => {
  held = null
  await act(async () => release())
  await settled()
}
/** The agent above leaves this question to the person. */
export const passOn = (id: string) => {
  store = store.map((each) =>
    each.questionId === id ? { ...each, waitsOnAgent: false } : each,
  )
}
const backend = {
  id: 'real',
  stream: () => {
    messageArrives()
    const next = async () => ({ done: true, value: undefined })
    return { [Symbol.asyncIterator]: () => ({ next }) }
  },
  onAskChanged: (_id: string, onEvent: () => void) => {
    const before = ring
    ring = () => {
      before()
      onEvent()
    }
    return () => {}
  },
  questions: {
    list: async () => {
      await held
      return { questions: store, cardTakesMessages: card }
    },
    answer,
    close,
  },
} as unknown as ChatBackend

/** What changes while a test runs. */
export const state = { draft: '', files: [] as Attachment[] }
let root: Root
export type Mocks = { ctx: Record<string, unknown> | null }
export const appended = vi.fn()

export function setUpTestChat(mocks: Mocks) {
  // Each draws the whole chat: slow beside other tests, and one that is cut
  // off fails those after it.
  vi.setConfig({ testTimeout: 30_000 })
  // The editors scroll to the caret, and jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    localStorage.clear()
    sessionStorage.clear()
    reloadDraftsForTests()
    state.draft = 'half a thought'
    state.files = []
    for (const name of Object.keys(extras)) {
      delete extras[name as keyof ChatBackend]
    }
    store = []
    card = false
    ring = () => {}
    held = null
    answer
      .mockReset()
      .mockImplementation(async (_s, entry, answers) =>
        settle(entry.questionId, { answers, outcome: 'answered' }),
      )
    close
      .mockReset()
      .mockImplementation(async (_s, entry) =>
        settle(entry.questionId, { outcome: 'dismissed' }),
      )
    appended.mockReset()
    mocks.ctx = {
      conversations: [],
      connectionState: 'connected',
      harnessStatus: {
        present: true,
        loading: false,
        installing: false,
        error: null,
      },
      getDraftText: () => state.draft,
      setDraftText: (_id: string, text: string) => {
        state.draft = text
      },
      getDraftAttachments: () => (state.files.length ? state.files : undefined),
      setDraftAttachments: (_id: string, files: Attachment[]) => {
        state.files = files
      },
      saveDraftNow: async () => {},
    }
    root = createRoot(document.body.appendChild(document.createElement('div')))
  })
  afterEach(async () => {
    await act(async () => root.unmount())
    document.body.innerHTML = ''
    vi.unstubAllGlobals()
  })
}

export const noop = () => {}
/** A reload: the page goes, what the browser stored stays. */
export const reload = async () => {
  await act(async () => root.unmount())
  reloadDraftsForTests()
  root = createRoot(document.body.appendChild(document.createElement('div')))
}
export const settled = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
/** Once this holds: a file is read from the disk first, however long it takes. */
export const until = async (holds: () => void) => {
  await act(async () => vi.waitFor(holds, { timeout: 10_000 }))
  await settled()
}
export const show = async (conversation = chat, views = ['a']) => {
  const testBackend = { ...backend, ...extras }
  await act(async () =>
    root.render(
      <TooltipProvider>
        {views.map((view) => (
          <ChatView
            key={view}
            conversation={conversation}
            backend={testBackend}
            modelOptions={[]}
            catalogLoading={false}
            onUpdateModel={noop}
            onUpdateThinkingLevel={noop}
            onUpdateWorkingDir={noop}
            onAppendMessage={appended}
            onPatchMessage={noop}
            onCompactConversation={noop}
          />
        ))}
      </TooltipProvider>,
    ),
  )
  await settled()
}
export const arrives = async (...entries: AskEntry[]) => {
  store = [...store, ...entries]
  await act(async () => ring())
  await settled()
}
export const field = (at = 0) =>
  document.querySelectorAll('.composer-editor')[at] as HTMLElement & {
    __lexicalEditor: LexicalEditor
  }
export const type = async (text: string, at = 0) => {
  await act(async () => loadEditorText(field(at).__lexicalEditor, text))
  await settled()
}
/** A key pressed in the message box; what it types is the test's to load. */
export const strike = async (key: string, at = 0) => {
  await act(async () => {
    field(at).dispatchEvent(new FocusEvent('focusin', { bubbles: true }))
    field(at).dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true }),
    )
  })
}
export const pause = (ms: number) =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms))
  })
export const enter = async (at = 0, init: KeyboardEventInit = {}) => {
  await act(async () => {
    field(at).dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Enter',
        code: 'Enter',
        keyCode: 13,
        bubbles: true,
        cancelable: true,
        ...init,
      }),
    )
  })
  await settled()
}
/** The questions on screen, with the lines under them. */
export const panels = () =>
  [...document.querySelectorAll('[data-slot="composer-banner"]')].filter(
    (banner) => banner.querySelector('[data-question-panel]'),
  )
/** A button of the question or of its actions in the composer. */
export const button = (name: string, at = 0) => {
  const footer = document.querySelectorAll('footer')[at]
  return [...footer.querySelectorAll('button')].find(
    (each) =>
      each.getAttribute('aria-label') === name ||
      each.textContent?.startsWith(name),
  ) as HTMLButtonElement
}
export const click = async (name: string, at = 0) => {
  await act(async () => button(name, at).click())
}
export const advanced = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 250))
  })
export const sent = (): AskAnswer[][] =>
  answer.mock.calls.map((call) => call[2])
