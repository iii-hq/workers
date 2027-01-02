// @vitest-environment jsdom
import { $getRoot, type LexicalEditor } from 'lexical'
import { act, type ComponentProps } from 'react'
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
    model = 'anthropic::claude-sonnet-5-5',
    catalogLoading = false,
    /** `null`: the chat does not know it yet. */
    harness = 'iii',
    ...queue
  }: {
    model?: string | null
    catalogLoading?: boolean
    harness?: string | null
  } & Pick<
    ComponentProps<typeof Composer>,
    | 'submitBlocked'
    | 'holdSubmit'
    | 'insertsWait'
    | 'dropHeld'
    | 'onHeldDropped'
    | 'queuedForEdit'
    | 'onEditQueued'
    | 'onReserveQueued'
    | 'onAbandonQueued'
    | 'initialText'
  > = {},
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
        {...queue}
      />,
    ),
  )
}

const pressEnter = () => press('Enter')
async function press(key: 'Enter' | 'ArrowUp') {
  const editor = document.querySelector<HTMLElement>('[contenteditable="true"]')
  expect(editor).not.toBeNull()
  await act(async () => {
    editor?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: key,
        keyCode: key === 'Enter' ? 13 : 38,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
}

function editor(): LexicalEditor {
  const box = document.querySelector('[contenteditable="true"]') as
    | (HTMLElement & { __lexicalEditor: LexicalEditor })
    | null
  if (!box) throw new Error('no editor')
  return box.__lexicalEditor
}

/** The person changes the draft to `text`. */
async function edit(text: string) {
  await act(async () => {
    loadEditorText(editor(), text)
    const later = new Promise((resolve) => setTimeout(resolve, 0))
    if (vi.isFakeTimers()) vi.advanceTimersByTime(0)
    await later
  })
}

// Prevents: the message is back in the draft with its files in front of it.
it.each(['', 'really, '])(
  'a queued message put aside with its box keeps its files where they stand (typed: %j)',
  async (typed) => {
    const onAbandonQueued = vi.fn()
    const file = { id: 'a1', name: 'plan.txt', type: 'text/plain', size: 1 }
    const queued = {
      text: 'why is  slow',
      attachments: [{ ...file, offset: 7 }],
    }
    await render(vi.fn(), {
      initialText: '',
      queuedForEdit: [{ id: 'q', ...queued }],
      onEditQueued: vi.fn(),
      onReserveQueued: async () => true,
      onAbandonQueued,
    })
    await press('ArrowUp')
    await act(async () => {
      if (typed)
        editor().update(() => $getRoot().selectStart().insertText(typed))
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    await act(async () => root?.unmount())
    root = null
    expect(onAbandonQueued).toHaveBeenCalledExactlyOnceWith('q', {
      text: `${typed}${queued.text}`,
      attachments: [{ ...file, offset: typed.length + 7 }],
    })
  },
)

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

  it('an edit of a queued message goes back to the queue', async () => {
    const onSubmit = vi.fn()
    const onEditQueued = vi.fn()
    const queue = {
      onEditQueued,
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(onSubmit, queue)
    await edit('')
    await press('ArrowUp')
    expect(document.body.textContent).toContain('the queued one')
    await render(onSubmit, { ...queue, ...loading })
    await press('Enter')
    expect(onEditQueued).not.toHaveBeenCalled()
    await render(onSubmit, queue)
    expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('q1', {
      text: 'the queued one',
      attachments: [],
    })
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('an edit is kept when its message turns out to be with the agent', async () => {
    const onSubmit = vi.fn()
    const onEditQueued = vi.fn()
    let answer = (_reserved: boolean) => {}
    const queue = {
      onEditQueued,
      onReserveQueued: () =>
        new Promise<boolean>((resolve) => {
          answer = resolve
        }),
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(onSubmit, queue)
    await edit('')
    await press('ArrowUp')
    await edit('the queued one, changed')
    await render(onSubmit, { ...queue, ...loading })
    await press('Enter')
    expect(onEditQueued).not.toHaveBeenCalled()
    await act(async () => answer(false))
    expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('q1', {
      text: 'the queued one, changed',
      attachments: [],
    })
    await render(onSubmit, queue)
    expect(onEditQueued).toHaveBeenCalledOnce()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('an Enter on an unchanged message that went brings nothing back', async () => {
    const onEditQueued = vi.fn()
    let answer = (_reserved: boolean) => {}
    const queue = {
      onEditQueued,
      onReserveQueued: () =>
        new Promise<boolean>((resolve) => {
          answer = resolve
        }),
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(vi.fn(), queue)
    await edit('')
    await press('ArrowUp')
    await render(vi.fn(), { ...queue, ...loading })
    await press('Enter')
    await act(async () => answer(false))
    expect(onEditQueued).not.toHaveBeenCalled()
  })

  it('without an Enter, an edit of a message that went is not sent', async () => {
    const onEditQueued = vi.fn()
    const queue = {
      onEditQueued,
      onReserveQueued: async () => false,
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(vi.fn(), queue)
    await edit('')
    await press('ArrowUp')
    expect(onEditQueued).not.toHaveBeenCalled()
    expect(document.body.textContent).not.toContain('the queued one')
  })

  it('an edit stays an edit when what it waited for failed', async () => {
    const onSubmit = vi.fn()
    const onEditQueued = vi.fn()
    const onHeldDropped = vi.fn()
    const queue = {
      onEditQueued,
      onHeldDropped,
      dropHeld: 0,
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(onSubmit, queue)
    await edit('')
    await press('ArrowUp')
    await render(onSubmit, { ...queue, ...loading })
    await press('Enter')
    // Failed, and the chat can send again: both in one go.
    await render(onSubmit, { ...queue, dropHeld: 1 })
    expect(onEditQueued).not.toHaveBeenCalled()
    expect(onSubmit).not.toHaveBeenCalled()
    expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('failed')
    expect(document.body.textContent).toContain('the queued one')
  })

  it('is over when the chat comes into a block that stays', async () => {
    const onSubmit = vi.fn()
    const onHeldDropped = vi.fn()
    await render(onSubmit, { ...loading, onHeldDropped })
    await pressEnter()
    await render(onSubmit, { submitBlocked: true, onHeldDropped })
    expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('blocked')
    await render(onSubmit, { onHeldDropped })
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('is over, and said to be, when another box takes its place', async () => {
    const onSubmit = vi.fn()
    const onHeldDropped = vi.fn()
    const loading = { submitBlocked: true, holdSubmit: true }
    await render(onSubmit, { ...loading, onHeldDropped })
    await act(async () => root?.render(null))
    expect(onHeldDropped).not.toHaveBeenCalled()
    await render(onSubmit, { ...loading, onHeldDropped })
    await pressEnter()
    await act(async () => root?.render(null))
    expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('replaced')
    expect(onSubmit).not.toHaveBeenCalled()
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

  it('stays with the person when the chat gives it back', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, loading)
    await pressEnter()
    // Both in one: sending is possible again, and it must not go.
    const onHeldDropped = vi.fn()
    await render(onSubmit, { dropHeld: 1, onHeldDropped })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('failed')
    expect(document.body.textContent).toContain(PROMPT)
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledOnce()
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

  it('an insert behind a message on its way is not called off by typing', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { ...loading, insertsWait: true })
    await edit('')
    await act(async () => {
      insertIntoComposer('Tree: Pear', { submit: true })
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(document.body.textContent).not.toContain('Tree: Pear')
    await edit('W')
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Tree: Pear',
      attachments: [],
    })
    expect(document.body.textContent).toContain('W')
  })

  it('an insert goes before the message that was sent after it', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { ...loading, insertsWait: true })
    await edit('')
    const insert = (text: string) =>
      act(async () => insertIntoComposer(text, { submit: true }))
    await insert('one')
    await edit('mine')
    await pressEnter()
    await insert('two')
    await render(onSubmit)
    expect(onSubmit.mock.calls.map(([sent]) => sent.text)).toEqual([
      'one',
      'mine',
      'two',
    ])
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

  it('waits for the chat and then for the models, and goes once', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { ...noModelsYet, ...loading })
    await pressEnter()
    await render(onSubmit, noModelsYet)
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
  })

  describe('when no model comes', () => {
    beforeEach(() => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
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

    it('does not wait longer because Enter was pressed again', async () => {
      const onSubmit = vi.fn()
      await render(onSubmit, noModelsYet)
      await pressEnter()
      await pass(10_000)
      await pressEnter()
      await pass(5_000)
      expect(onSubmit).toHaveBeenCalledOnce()
    })

    it('has waited already when something else held it before', async () => {
      const onSubmit = vi.fn()
      await render(onSubmit, { ...noModelsYet, ...loading })
      await pressEnter()
      await pass(15_000)
      expect(onSubmit).not.toHaveBeenCalled()
      await render(onSubmit, noModelsYet)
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

  it('goes to the harness and the model the person picks meanwhile', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, noModelsYet)
    await pressEnter()
    await render(onSubmit, { ...noModelsYet, harness: 'codex' })
    expect(onSubmit).not.toHaveBeenCalled()
    await render(onSubmit, { harness: 'codex' })
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: PROMPT,
      attachments: [],
    })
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
