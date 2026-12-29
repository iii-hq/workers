// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { FollowUp } from '@/lib/follow-up'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'
import { loadEditorText } from './LexicalShell'

const PROMPT = 'Why five attempts and not eight?'

let root: Root | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  document.body.innerHTML = ''
})

const QUEUED = { id: 'q-1', attachments: [] as Attachment[] }
const onEditQueued = vi.fn()

async function render(
  onSubmit: () => void,
  {
    submitBlocked = false,
    holdSubmit = false,
    followUp,
    dropHeldSubmit = 0,
    workingDir = '/work/pears' as string | null,
    initialAttachments = undefined as Attachment[] | undefined,
    initialText = PROMPT,
    chat = 'a',
    editing,
  }: {
    submitBlocked?: boolean
    holdSubmit?: boolean
    followUp?: FollowUp
    dropHeldSubmit?: number
    workingDir?: string | null
    initialAttachments?: Attachment[]
    initialText?: string
    chat?: string
    /** The queued message that is open in the box. */
    editing?: string
  } = {},
) {
  await act(async () =>
    root?.render(
      <Composer
        key={chat}
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        initialText={initialText}
        initialAttachments={initialAttachments}
        workingDir={workingDir}
        submitBlocked={submitBlocked}
        holdSubmit={holdSubmit}
        followUp={followUp}
        dropHeldSubmit={dropHeldSubmit}
        queuedForEdit={editing ? [{ ...QUEUED, text: editing }] : undefined}
        editQueuedRequest={editing ? { id: QUEUED.id, nonce: 1 } : undefined}
        onEditQueued={onEditQueued}
      />,
    ),
  )
}

async function pressEnter(modifiers: KeyboardEventInit = {}) {
  const editor = document.querySelector<HTMLElement>('[contenteditable="true"]')
  expect(editor).not.toBeNull()
  await act(async () => {
    editor?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Enter',
        code: 'Enter',
        keyCode: 13,
        bubbles: true,
        cancelable: true,
        ...modifiers,
      }),
    )
  })
}

/** The person changes the draft to `text`. */
async function edit(text: string) {
  const editor = document.querySelector('[contenteditable="true"]') as
    | (HTMLElement & { __lexicalEditor: LexicalEditor })
    | null
  if (!editor) throw new Error('no editor')
  await act(async () => {
    loadEditorText(editor.__lexicalEditor, text)
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

describe('an Enter while the chat cannot send yet', () => {
  it('sends at once when nothing blocks it', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
  })

  it('is held while the transcript loads, then sent once', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { submitBlocked: true, holdSubmit: true })
    await pressEnter()
    expect(onSubmit).not.toHaveBeenCalled()
    // The text stays in the editor until it goes.
    expect(document.body.textContent).toContain(PROMPT)

    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
    await render(onSubmit, { submitBlocked: true, holdSubmit: true })
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('still does the opposite when it was asked to', async () => {
    const onSubmit = vi.fn()
    const loading = { submitBlocked: true, holdSubmit: true }
    await render(onSubmit, { ...loading, followUp: 'steer' })
    await pressEnter({ ctrlKey: true })
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit, { followUp: 'steer' })
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
      opposite: true,
    })
  })

  it('is still ignored when the block is not one to wait out', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { submitBlocked: true })
    await pressEnter()
    await render(onSubmit)
    expect(onSubmit).not.toHaveBeenCalled()
  })

  const loading = { submitBlocked: true, holdSubmit: true }

  it('stays in the box when what it was for is gone, until the next one', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await render(onSubmit, { dropHeldSubmit: 1 })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain(PROMPT)
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
  })

  it('does not go into the chat that is opened next', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    // ChatPanel gives each chat a view of its own, by its id.
    const other = vi.fn()
    await render(other, { chat: 'b' })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(other).not.toHaveBeenCalled()
  })

  it('stays in the box when the chat has another folder by then', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await render(onSubmit, { ...loading, workingDir: '/home/default' })
    await render(onSubmit, { workingDir: '/home/default' })
    expect(onSubmit).not.toHaveBeenCalled()
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('goes when the folder only became known while the chat loaded', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { ...loading, workingDir: null })
    await pressEnter()
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('is held for a file without words, and for a click on Send', async () => {
    const plan = { id: 'f', name: 'plan.txt', type: 'text/plain', size: 1 }
    const draft = { initialText: '', initialAttachments: [plan] }
    const onSubmit = vi.fn()
    await render(onSubmit, { ...loading, ...draft })
    const send = document.querySelector<HTMLButtonElement>(
      '[aria-label="send message"]',
    )
    await act(async () => send?.click())
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit, draft)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: '',
      attachments: [plan],
    })
  })

  it('is over once a queued message is opened, whose edit it does not save', async () => {
    onEditQueued.mockClear()
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await render(onSubmit, { ...loading, editing: 'And the plums' })
    const send = document.querySelector<HTMLButtonElement>(
      '[aria-label="send message"]',
    )
    expect(document.body.textContent).toContain('And the plums')
    expect(send?.disabled).toBe(true)
    await render(onSubmit, { editing: 'And the plums' })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(onEditQueued).not.toHaveBeenCalled()
    expect(send?.disabled).toBe(false)
  })

  it('is forgotten once the text is erased', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await edit('')
    await render(onSubmit)
    await edit('W')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('does not send words written after it', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await edit(`${PROMPT} Or rather, wh`)
    await render(onSubmit)
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain('Or rather, wh')
  })

  it('counts again when pressed on the new text', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await edit('Why five?')
    await pressEnter()
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Why five?',
      attachments: [],
    })
  })

  it('an insert that sends itself is forgotten once it is erased', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await edit('')
    await act(async () => {
      insertIntoComposer('Tree: Pear', { submit: true })
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(document.body.textContent).toContain('Tree: Pear')
    await edit('')
    await render(onSubmit)
    await edit('W')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('an insert that sends itself goes when the chat has loaded', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await edit('')
    await act(async () => {
      insertIntoComposer('Tree: Pear', { submit: true })
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Tree: Pear',
      attachments: [],
    })
  })
})
