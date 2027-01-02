// @vitest-environment jsdom
import { CONTROLLED_TEXT_INSERTION_COMMAND, type LexicalEditor } from 'lexical'
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { confirmMove } from '@/lib/backend/approval-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  insertIntoComposer,
  onComposerFocusRequest,
} from '@/lib/composer-insert'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { StoredPick } from '@/lib/sessions/pending-handover'
import type { Attachment, Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/backend/approval-settings', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  confirmMove: vi.fn().mockResolvedValue('accepted'),
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    throw new Error('no engine in tests')
  },
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))

import { ChatView } from './ChatView'

const agent = (id: string, name: string): HarnessEntry => ({
  ...BUILT_IN_HARNESS,
  id,
  name,
  capabilities: {
    ...ALL_HARNESS_CAPABILITIES,
    switch_from: true,
    switch_to: true,
  },
})
const pick = (harness: string) => ({ harness, model: 'anthropic::opus' })
const TEXT = 'Fix the parser'
const FILE: Attachment = {
  id: 'f1',
  name: 'notes.txt',
  file: new File(['a'], 'notes.txt', { type: 'text/plain' }),
  size: 1,
  type: 'text/plain',
}

// The editor scrolls to what is typed; jsdom measures no text.
Range.prototype.getBoundingClientRect = () => new DOMRect()

let root: Root
let host: HTMLDivElement
let draft: { text: string; files: Attachment[] }
let pickElsewhere: (pick: StoredPick | null) => void
const stream = vi.fn()
const pickHarness = vi.fn()
const onAppendMessage = vi.fn()

beforeEach(() => {
  // The whole chat with its editor is drawn here, which a busy machine does slowly.
  vi.setConfig({ testTimeout: 20_000 })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  vi.clearAllMocks()
  pickHarness.mockReset().mockResolvedValue({
    status: 'picked',
    pending: { ...pick('claude-code'), needs_yes: QUESTION },
  })
  stream.mockImplementation(async function* () {
    yield { kind: 'assistant-end' }
  })
  setChatCapabilitiesForTests({ harnesses: true })
  setHarnessCatalogForTests(null)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

const agentsRead = () =>
  act(async () =>
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        BUILT_IN_HARNESS,
        agent('codex', 'Codex'),
        agent('claude-code', 'Claude Code'),
        agent('opencode', 'OpenCode'),
      ],
      switchesWithNextMessage: true,
    }),
  )

/** A chat with a half-written message and a file, opened with this pick. */
async function open(
  picked: string | StoredPick | null,
  over: Partial<Conversation> = {},
) {
  draft = { text: TEXT, files: [FILE] }
  function Host() {
    const [conversation, set] = useState<Conversation>({
      id: 's-1',
      title: 'Chat',
      model: 'openai::gpt',
      harness: 'codex',
      started: true,
      hydrated: true,
      status: 'idle',
      messages: [
        { id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 },
      ],
      createdAt: 1,
      updatedAt: 2,
      sessionMetadata: picked
        ? {
            pending_handover:
              typeof picked === 'string' ? pick(picked) : picked,
          }
        : {},
      ...over,
    })
    pickElsewhere = (next) =>
      set((c) => ({
        ...c,
        sessionMetadata: next ? { pending_handover: next } : {},
      }))
    mocks.ctx = {
      conversations: [],
      connectionState: 'connected',
      harnessStatus: {
        present: true,
        loading: false,
        installing: false,
        error: null,
      },
      getDraftText: () => draft.text,
      getDraftAttachments: () => draft.files,
      setDraftText: (_id: string, text: string) => {
        draft.text = text
      },
      setDraftAttachments: (_id: string, files: Attachment[]) => {
        draft.files = files
      },
      settleUnsentMessage: vi.fn(),
      newChatModel: () => null,
      setHarness: vi.fn(),
      setPendingHandover: (_id: string, next: StoredPick | null) =>
        pickElsewhere(next),
    }
    return (
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={
            { id: 'mock', stream, pickHarness } as unknown as ChatBackend
          }
          modelOptions={[{ id: 'openai::gpt', label: 'GPT-6 Astra' }]}
          catalogLoading={false}
          onUpdateModel={vi.fn()}
          onUpdateThinkingLevel={vi.fn()}
          onUpdateWorkingDir={vi.fn()}
          onAppendMessage={onAppendMessage}
          onPatchMessage={vi.fn()}
          onCompactConversation={vi.fn()}
        />
      </TooltipProvider>
    )
  }
  await act(async () => root.render(<Host />))
}

const editor = () => {
  const found = host.querySelector<
    HTMLElement & { __lexicalEditor: LexicalEditor }
  >('[contenteditable="true"]')
  if (!found) throw new Error('no editor')
  return found
}
const pressEnter = () =>
  act(async () => {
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
const line = () => host.querySelector('[data-handover="pending"]')
const notices = () =>
  onAppendMessage.mock.calls
    .map(([, message]) => message)
    .filter(({ role }) => role === 'system')
    .map(({ content, tone }) => [tone, content])
const AGAIN = (name: string) => [
  'info',
  `This chat goes to ${name} with your next message. Send it again to hand the chat over.`,
]

it('stays in the composer when a pick turns up that the page had not shown', async () => {
  await open('claude-code')
  const before = editor()
  before.focus()
  await pressEnter()
  expect(line()).toBeNull()
  await agentsRead()
  await act(async () => vi.dynamicImportSettled())
  expect(line()).not.toBeNull()
  expect(stream).not.toHaveBeenCalled()
  // The same composer, with its words, its file and the caret.
  expect(editor()).toBe(before)
  expect(document.activeElement).toBe(before)
  expect(before.textContent).toContain(TEXT)
  expect(draft.files).toEqual([FILE])
  expect(notices()).toEqual([AGAIN('Claude Code')])
  await pressEnter()
  expect(stream).toHaveBeenCalledOnce()
  expect(stream.mock.calls[0][2]).toMatchObject({ harness: 'claude-code' })
})

it('goes out by itself when there turns out to be no pick', async () => {
  await open('claude-code')
  await pressEnter()
  await act(async () => {
    pickElsewhere(null)
  })
  await agentsRead()
  expect(stream).toHaveBeenCalledOnce()
  expect(notices()).toEqual([])
})

/** A chat with a pick that is being taken back, and an answer that waits for it.
 *  Answers what the harness then says is picked. */
async function answerWhileTakenBack() {
  let settle = (_pending: StoredPick | null) => {}
  pickHarness.mockReturnValue(
    new Promise((resolve) => {
      settle = (pending) => resolve({ status: 'picked', pending })
    }),
  )
  await agentsRead()
  await open('claude-code')
  const stay = [...host.querySelectorAll('button')].find(
    (button) => button.textContent === 'Stay with Codex',
  )
  await act(async () => stay?.click())
  await act(async () => {
    insertIntoComposer('An answer', { submit: true })
  })
  expect(stream).not.toHaveBeenCalled()
  return (pending: StoredPick | null) => act(async () => settle(pending))
}

it('goes to the agent that was shown when it was given', async () => {
  const settle = await answerWhileTakenBack()
  await settle(null)
  expect(stream).toHaveBeenCalledOnce()
  expect(stream.mock.calls[0][0]).toBe('An answer')
  expect(stream.mock.calls[0][2]).toMatchObject({ harness: 'codex' })
  expect(notices()).toEqual([])
})

it('stays when another agent was picked while it waited', async () => {
  const settle = await answerWhileTakenBack()
  const before = draft.text
  expect(before).toContain(TEXT)
  await settle(pick('opencode'))
  expect(stream).not.toHaveBeenCalled()
  expect(draft.text).toBe(`${before.trim()}\n\nAn answer`)
  expect(draft.files).toEqual([FILE])
  expect(editor().textContent).toContain('An answer')
  expect(notices()).toEqual([AGAIN('OpenCode')])
})

const QUESTION = {
  id: 'yes_1',
  sentence: 'It may ask less.',
  mode: 'manual',
  valid_for_ms: 60000,
}
const agreeButton = () => {
  const found = [...host.querySelectorAll('button')].find(
    (button) => button.textContent === 'Agree',
  )
  if (!found) throw new Error('no button to agree')
  return found
}

/** The person has read the line: a click at once would not count. */
const read = () => {
  const now = Date.now()
  vi.spyOn(Date, 'now').mockImplementation(() => now + 1_000)
}
afterEach(() => vi.restoreAllMocks())

/** Types as a person does: each key goes to whatever has the focus. */
const type = (text: string) =>
  act(async () => {
    for (const letter of text) {
      read()
      const target = document.activeElement as HTMLElement
      if (target instanceof HTMLButtonElement) {
        if (letter === ' ') target.click()
      } else if (target === editor()) {
        editor().__lexicalEditor.dispatchCommand(
          CONTROLLED_TEXT_INSERTION_COMMAND,
          letter,
        )
      }
    }
  })
const MISSING = 'To send this message to Claude Code, press Agree first.'

it('waits for the yes: Enter, held down too, and the next words are none', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  editor().focus()
  await pressEnter()
  expect(document.activeElement).toBe(editor())
  expect(editor().textContent).toContain(TEXT)
  expect(draft.files).toEqual([FILE])
  await type(' Also this')
  await pressEnter()
  await pressEnter()
  expect(stream).not.toHaveBeenCalled()
  expect(pickHarness).toHaveBeenCalledTimes(3)
  expect(confirmMove).not.toHaveBeenCalled()
  expect(document.activeElement).toBe(editor())
  expect(editor().textContent).toContain(TEXT)
  expect(editor().textContent).toContain('Also this')
  expect(draft.files).toEqual([FILE])
  expect(notices()).toEqual([['warn', MISSING]])
})

it('sends once when the same pick was approved on another device', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  pickHarness.mockResolvedValueOnce({
    status: 'picked',
    pending: pick('claude-code'),
  })
  await pressEnter()
  expect(pickHarness).toHaveBeenCalledOnce()
  expect(confirmMove).not.toHaveBeenCalled()
  expect(stream).toHaveBeenCalledOnce()
  expect(stream.mock.calls[0][2]).toMatchObject({ harness: 'claude-code' })
  expect(notices()).toEqual([])
})

it('lets an answer to iii’s own question go out without the yes', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    {
      harness: 'iii',
      messages: [
        {
          id: 'q1',
          role: 'function-call',
          functionId: 'harness::ask',
          functionCallId: 'c1',
          input: {},
          output: {
            content: [{ type: 'text', text: 'awaiting answer' }],
            details: { status: 'awaiting_answer', question_id: 'q-1' },
          },
          createdAt: 1,
        },
      ],
    },
  )
  await pressEnter()
  expect(stream).toHaveBeenCalledOnce()
  expect(notices()).toEqual([])
})

it('hands the chat over with the message after the yes', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  pickHarness.mockResolvedValue({
    status: 'picked',
    pending: pick('claude-code'),
  })
  const onFocus = vi.fn()
  const off = onComposerFocusRequest(onFocus)
  read()
  await act(async () => agreeButton().click())
  off()
  expect(onFocus).toHaveBeenCalledOnce()
  expect(pickHarness).toHaveBeenCalledExactlyOnceWith(
    's-1',
    'claude-code',
    expect.objectContaining({ model: 'anthropic::opus' }),
  )
  expect(confirmMove).toHaveBeenCalledExactlyOnceWith(
    's-1',
    'claude-code',
    QUESTION,
  )
  expect(host.textContent).not.toContain(QUESTION.sentence)
  await pressEnter()
  expect(stream).toHaveBeenCalledOnce()
  expect(stream.mock.calls[0][2]).toMatchObject({ harness: 'claude-code' })
})

it('keeps the draft, files and pick when the gate refuses the page', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  vi.mocked(confirmMove).mockResolvedValueOnce('refused')
  read()
  await act(async () => agreeButton().click())
  expect(notices()).toEqual([
    [
      'warn',
      "This can't be confirmed here yet. Stay with iii, or start a new chat with Claude Code.",
    ],
  ])
  expect(line()?.textContent).toContain(QUESTION.sentence)
  expect(editor().textContent).toContain(TEXT)
  expect(draft.files).toEqual([FILE])
  expect(pickHarness).not.toHaveBeenCalled()
  expect(stream).not.toHaveBeenCalled()
})

it('goes on asking when another question holds by then', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  pickHarness.mockResolvedValue({
    status: 'picked',
    pending: {
      ...pick('claude-code'),
      needs_yes: { ...QUESTION, id: 'yes_2', sentence: 'It asks nothing.' },
    },
  })
  const onFocus = vi.fn()
  const off = onComposerFocusRequest(onFocus)
  read()
  await act(async () => agreeButton().click())
  off()
  expect(line()?.textContent).toContain('It asks nothing.')
  expect(onFocus).toHaveBeenCalledOnce()
})

it('puts words from elsewhere into the draft while the yes is missing', async () => {
  await agentsRead()
  await open(
    { ...pick('claude-code'), needs_yes: QUESTION },
    { harness: 'iii' },
  )
  await act(async () => insertIntoComposer('An answer', { submit: true }))
  expect(stream).not.toHaveBeenCalled()
  expect(draft.text).toContain('An answer')
  expect(draft.text).toContain(TEXT)
  expect(notices()).toEqual([['warn', MISSING]])
})
