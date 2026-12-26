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
  {
    submitBlocked = false,
    holdSubmit = false,
    model = 'anthropic::claude-sonnet-5-5' as string | null,
    catalogLoading = false,
    /** `null`: the chat does not know it yet. */
    harness = 'iii' as string | null,
  } = {},
) {
  await act(async () =>
    root?.render(
      <Composer
        model={model}
        catalogLoading={catalogLoading}
        harness={harness ?? undefined}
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
    await Promise.resolve()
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

  const noModelsYet = { model: null, catalogLoading: true }

  it('is held while the list of models loads, then sent once', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, noModelsYet)
    await pressEnter()
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain(PROMPT)
    // The list is here, the chat takes its model a moment later.
    await render(onSubmit, { model: null })
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
  })

  describe('when no model comes', () => {
    beforeEach(() => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    })
    afterEach(() => {
      vi.useRealTimers()
    })
    const pass = (ms: number) =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms)
      })

    it('goes the usual way a moment after the list, however often the chat renders', async () => {
      const onSubmit = vi.fn()
      await render(onSubmit, noModelsYet)
      await pressEnter()
      for (let i = 0; i < 4; i += 1) {
        await render(() => onSubmit(), { model: null })
        await pass(300)
      }
      expect(onSubmit).toHaveBeenCalledOnce()
    })

    it('goes the usual way when the list does not load at all', async () => {
      const onSubmit = vi.fn()
      await render(onSubmit, noModelsYet)
      await pressEnter()
      await pass(14_000)
      expect(onSubmit).not.toHaveBeenCalled()
      await pass(1_000)
      expect(onSubmit).toHaveBeenCalledOnce()
    })

    it('leaves alone what else waits for a model', async () => {
      const onSubmit = vi.fn()
      await render(onSubmit, noModelsYet)
      await pressEnter()
      await edit('')
      await act(async () => {
        insertIntoComposer('Tree: Pear', { submit: true })
      })
      await render(onSubmit, { model: null })
      await pass(20_000)
      expect(onSubmit).not.toHaveBeenCalled()
      await render(onSubmit)
      expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
        text: 'Tree: Pear',
        attachments: [],
      })
    })
  })

  it('is forgotten when the person picks another harness', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, noModelsYet)
    await pressEnter()
    await render(onSubmit, { ...noModelsYet, harness: 'codex' })
    await render(onSubmit, { harness: 'codex' })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain(PROMPT)
  })

  it.each(['iii', 'codex'])(
    'is still held when the chat learns that its harness is %s',
    async (harness) => {
      const onSubmit = vi.fn()
      await render(onSubmit, { ...noModelsYet, harness: null })
      await pressEnter()
      await render(onSubmit, { ...noModelsYet, harness })
      expect(onSubmit).not.toHaveBeenCalled()
      await render(onSubmit, { harness })
      expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
        text: PROMPT,
        attachments: [],
      })
    },
  )

  it('is not sent when the text changed while the models loaded', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, noModelsYet)
    await pressEnter()
    await edit(`${PROMPT} Or rather, wh`)
    await render(onSubmit)
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('without a model and nothing loading it goes the usual way at once', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { model: null })
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledOnce()
  })
})
