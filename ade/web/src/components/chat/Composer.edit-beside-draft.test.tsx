// @vitest-environment jsdom
import { type LexicalEditor, UNDO_COMMAND } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'
import { loadEditorText } from './LexicalShell'
import type { QueuedForEdit } from './queue-history'

/** A waiting message is opened while the person's own draft is in the box. */

const plan: Attachment = {
  id: 'plan',
  name: 'plan.txt',
  type: 'text/plain',
  size: 1,
}
const DRAFT = 'read  and answer'

let root: Root
let queue: QueuedForEdit[]
/** What the chat keeps of the draft. */
let stored: { text: string; attachments: Attachment[] }
let editRequest:
  | {
      id: string
      nonce: number
      edit?: { text: string; attachments: Attachment[] }
    }
  | undefined
let cancelRequest: number

const onSubmit = vi.fn()
const onEditQueued = vi.fn()
const onReleaseQueued = vi.fn()
const onAbandonQueued = vi.fn()
const onReserveQueued = vi.fn(async (_id: string) => true)
const onTextChange = vi.fn((text: string) => {
  stored.text = text
})
const onAttachmentsChange = vi.fn((attachments: Attachment[]) => {
  stored.attachments = attachments
})

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret of a box with the focus; jsdom has no layout, and
  // the update would break off.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  vi.clearAllMocks()
  onReserveQueued.mockResolvedValue(true)
  queue = [
    { id: 'a', text: 'first', attachments: [] },
    {
      id: 'b',
      text: 'second',
      attachments: [{ ...plan, id: 'log', name: 'log.txt' }],
    },
  ]
  stored = { text: DRAFT, attachments: [{ ...plan, offset: 5 }] }
  editRequest = undefined
  cancelRequest = 0
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render()
  vi.clearAllMocks()
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const settle = () => new Promise((resolve) => setTimeout(resolve, 10))
const render = () =>
  act(async () => {
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        initialText={stored.text}
        initialAttachments={stored.attachments}
        storedDraft={() => stored}
        onTextChange={onTextChange}
        onAttachmentsChange={onAttachmentsChange}
        onSubmit={onSubmit}
        queuedForEdit={queue}
        editQueuedRequest={editRequest}
        cancelEditRequest={cancelRequest}
        onEditQueued={onEditQueued}
        onReserveQueued={onReserveQueued}
        onReleaseQueued={onReleaseQueued}
        onAbandonQueued={onAbandonQueued}
      />,
    )
    await settle()
  })
const box = () =>
  document.querySelector('[contenteditable="true"]') as HTMLElement & {
    __lexicalEditor: LexicalEditor
  }
const open = (id: string) => {
  editRequest = { id, nonce: (editRequest?.nonce ?? 0) + 1 }
  return render()
}
const cancel = () => {
  cancelRequest += 1
  return render()
}
const type = (text: string) =>
  act(async () => {
    loadEditorText(box().__lexicalEditor, text)
    await settle()
  })
const press = (key: string, keyCode: number) =>
  act(async () => {
    box().dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: key,
        keyCode,
        bubbles: true,
        cancelable: true,
      }),
    )
    await settle()
  })

/** The draft is in the box as it was, and nobody was told it had gone. */
async function expectTheDraft() {
  expect(box().textContent).toMatch(/^read .*plan\.txt.* and answer$/)
  expect(stored.text).toBe(DRAFT)
  expect(stored.attachments.map((a) => a.id)).toEqual(['plan'])
  expect(onTextChange).not.toHaveBeenCalledWith('')
  expect(onSubmit).not.toHaveBeenCalled()
  await press('Enter', 13)
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: DRAFT,
    attachments: [{ ...plan, offset: 5 }],
  })
}

it('Edit opens the message and leaves the draft with the chat', async () => {
  await open('b')
  expect(box().textContent).toContain('second')
  expect(box().textContent).toContain('log.txt')
  expect(box().textContent).not.toContain('plan.txt')
  expect(onReserveQueued).toHaveBeenCalledExactlyOnceWith('b')
  expect(onTextChange).not.toHaveBeenCalled()
  expect(onAttachmentsChange).not.toHaveBeenCalled()
})

it('Save sends the edit once and brings the draft back', async () => {
  await open('a')
  await type('first, better')
  await press('Enter', 13)
  expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('a', {
    text: 'first, better',
    attachments: [],
  })
  await expectTheDraft()
  expect(onEditQueued).toHaveBeenCalledOnce()
})

it('Cancel gives the message back unchanged and brings the draft back', async () => {
  await open('b')
  await type('something else')
  await cancel()
  expect(onReleaseQueued).toHaveBeenCalledExactlyOnceWith('b')
  expect(onEditQueued).not.toHaveBeenCalled()
  await expectTheDraft()
})

it('↓ past the newest brings the draft back', async () => {
  await open('b')
  await press('ArrowDown', 40)
  expect(onReleaseQueued).toHaveBeenCalledExactlyOnceWith('b')
  await expectTheDraft()
})

it('a message that already went leaves the draft', async () => {
  onReserveQueued.mockResolvedValue(false)
  await open('a')
  await expectTheDraft()
})

it('what was typed until the answer came is handed over', async () => {
  let answer = (_held: boolean) => {}
  onReserveQueued.mockReturnValue(
    new Promise<boolean>((resolve) => {
      answer = resolve
    }),
  )
  await open('a')
  await type('first, better')
  await act(async () => {
    answer(false)
    await settle()
  })
  expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith('a', {
    text: 'first, better',
    attachments: [],
  })
  await expectTheDraft()
})

// Prevents: a file added to the message lost, because its words were the same.
it('and so is a change of its files alone', async () => {
  let answer = (_held: boolean) => {}
  onReserveQueued.mockReturnValue(
    new Promise<boolean>((resolve) => {
      answer = resolve
    }),
  )
  await open('b')
  await act(async () => {
    document
      .querySelector<HTMLElement>('[aria-label="remove log.txt"]')
      ?.click()
    await settle()
  })
  await act(async () => {
    answer(false)
    await settle()
  })
  expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith('b', {
    text: 'second',
    attachments: [],
  })
})

it('a file stands in the message where it stood when it was sent', async () => {
  queue = [
    {
      id: 'c',
      text: 'look at  first',
      attachments: [{ ...plan, id: 'log', name: 'log.txt', offset: 8 }],
    },
  ]
  await open('c')
  expect(box().textContent).toMatch(/^look at .*log\.txt.* first$/)
  await press('Enter', 13)
  expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('c', {
    text: 'look at  first',
    attachments: [{ ...plan, id: 'log', name: 'log.txt', offset: 8 }],
  })
})

it('a message that goes while it is changed hands the change over', async () => {
  await open('a')
  await type('first, better')
  queue = queue.filter((row) => row.id !== 'a')
  await render()
  expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith(
    'a',
    { text: 'first, better', attachments: [] },
    true,
  )
  await expectTheDraft()
})

it('a box that goes away meanwhile hands the change over, not the draft', async () => {
  await open('a')
  await type('first, better')
  await act(async () => root.unmount())
  expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith('a', {
    text: 'first, better',
    attachments: [],
  })
  expect(stored.text).toBe(DRAFT)
  expect(stored.attachments.map((a) => a.id)).toEqual(['plan'])
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

it('from one unchanged message to the next, the draft waits', async () => {
  await open('a')
  await open('b')
  expect(onReleaseQueued).toHaveBeenCalledExactlyOnceWith('a')
  await cancel()
  await expectTheDraft()
})

it('undo mixes neither into the other', async () => {
  const undo = () =>
    act(async () => {
      box().__lexicalEditor.dispatchCommand(UNDO_COMMAND, undefined)
      await settle()
    })
  await open('a')
  await undo()
  expect(box().textContent).toBe('first')
  await cancel()
  await undo()
  await expectTheDraft()
})

it('an edit opened again after a reload shows its words, and is handed over when its message has gone', async () => {
  const edit = { text: 'first, but later', attachments: [] }
  editRequest = { id: 'a', nonce: 1, edit }
  onReserveQueued.mockResolvedValue(false)
  await render()
  expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith(
    'a',
    edit,
    false,
    true,
  )
  onReserveQueued.mockResolvedValue(true)
  editRequest = { id: 'a', nonce: 2, edit }
  await render()
  expect(box().textContent).toBe('first, but later')
})
