// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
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
  { submitBlocked = false, holdSubmit = false, dropHeldSubmit = 0 } = {},
) {
  await act(async () =>
    root?.render(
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
        dropHeldSubmit={dropHeldSubmit}
      />,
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
    // Each chat has a message box of its own (ChatPanel keys the view).
    await act(async () => root?.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    const other = vi.fn()
    await render(other)
    expect(onSubmit).not.toHaveBeenCalled()
    expect(other).not.toHaveBeenCalled()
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
