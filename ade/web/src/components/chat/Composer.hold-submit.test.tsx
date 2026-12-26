// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { Activity, act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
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

async function render(
  onSubmit: () => void,
  {
    submitBlocked = false,
    holdSubmit = false,
    hidden = false,
    more = {} as Partial<ComponentProps<typeof Composer>>,
  } = {},
) {
  await act(async () =>
    root?.render(
      <Activity mode={hidden ? 'hidden' : 'visible'}>
        <Composer
          model="anthropic::claude-sonnet-5-5"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          initialText={PROMPT}
          submitBlocked={submitBlocked}
          holdSubmit={holdSubmit}
          {...more}
        />
      </Activity>,
    ),
  )
}

async function pressEnter() {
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
      }),
    )
  })
}

function lexical() {
  const editor = document.querySelector('[contenteditable="true"]') as
    | (HTMLElement & { __lexicalEditor: LexicalEditor })
    | null
  if (!editor) throw new Error('no editor')
  return editor.__lexicalEditor
}

/** The person changes the draft to `text`. */
async function edit(text: string) {
  await act(async () => {
    loadEditorText(lexical(), text)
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

  it('is still ignored when the block is not one to wait out', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { submitBlocked: true })
    await pressEnter()
    await render(onSubmit)
    expect(onSubmit).not.toHaveBeenCalled()
  })

  const loading = { submitBlocked: true, holdSubmit: true }

  it('is forgotten when the person goes to another workspace', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    await render(onSubmit, { ...loading, hidden: true })
    await render(onSubmit)
    expect(onSubmit).not.toHaveBeenCalled()
    // The text is still there for them to send.
    expect(document.body.textContent).toContain(PROMPT)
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

describe('going to another workspace and back', () => {
  it('keeps what is written after a message was sent', async () => {
    const onSubmit = vi.fn()
    const onTextChange = vi.fn()
    const more = { onTextChange }
    await render(onSubmit, { more })
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledOnce()
    await edit('And the next')
    onTextChange.mockClear()
    await render(onSubmit, { hidden: true, more })
    await render(onSubmit, { more })
    expect(document.body.textContent).toContain('And the next')
    // Nor is the draft the chat keeps emptied.
    expect(onTextChange).not.toHaveBeenCalledWith('')
  })

  it('leaves a draft from another device alone when it only takes the caret', async () => {
    const onTextChange = vi.fn()
    await render(vi.fn(), { more: { initialText: undefined, onTextChange } })
    // An empty editor somebody has been in; the first change is never reported.
    await edit('')
    onTextChange.mockClear()
    await act(async () => {
      lexical().focus()
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(onTextChange).not.toHaveBeenCalled()
    // jsdom cannot place a caret in text.
    await act(async () => lexical().blur())
    await edit('My own')
    expect(onTextChange).toHaveBeenLastCalledWith('My own')
  })

  it('cannot wait with a queued message in the editor', async () => {
    const onSubmit = vi.fn()
    const queuedForEdit = [{ id: 'q1', text: 'Queued', attachments: [] }]
    const cantWait = () => document.querySelector('[data-unmount-when-left]')
    await render(onSubmit, { more: { queuedForEdit } })
    await edit('')
    expect(cantWait()).toBeNull()
    await render(onSubmit, {
      more: { queuedForEdit, editQueuedRequest: { id: 'q1', nonce: 1 } },
    })
    expect(document.body.textContent).toContain('Queued')
    expect(cantWait()).not.toBeNull()
  })
})
