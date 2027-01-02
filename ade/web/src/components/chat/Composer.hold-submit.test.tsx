// @vitest-environment jsdom
import { $getRoot, type LexicalEditor } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
import { setConnectionGone } from '@/lib/engine-return'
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
    ...queue
  }: Pick<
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
    | 'heldSends'
  > = {},
  key = 'first',
) {
  await act(async () =>
    root?.render(
      <Composer
        key={key}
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
    await new Promise((resolve) => setTimeout(resolve, 0))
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

  it('is forgotten when the connection goes meanwhile', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit, { submitBlocked: true, holdSubmit: true })
    await pressEnter()
    await act(async () => setConnectionGone(true))
    await render(onSubmit)
    await pressEnter()
    await act(async () => setConnectionGone(false))
    expect(onSubmit).not.toHaveBeenCalled()
    await pressEnter()
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('an insert that sends itself stays in the box without a connection', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    await act(async () => setConnectionGone(true))
    await act(async () => insertIntoComposer('And the peas', { submit: true }))
    await act(async () => setConnectionGone(false))
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain('And the peas')
  })

  it('an insert over a break waits for the draft while a queued message is edited', async () => {
    const onSubmit = vi.fn()
    const queue = {
      onEditQueued: vi.fn(),
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    }
    await render(onSubmit, queue)
    await edit('')
    await press('ArrowUp')
    await act(async () => setConnectionGone(true))
    await act(async () => insertIntoComposer('And the peas', { submit: true }))
    expect(document.body.textContent).not.toContain('And the peas')
    await act(async () => setConnectionGone(false))
    await render(onSubmit, queue)
    // The queued message goes to the agent, and its copy leaves the box.
    await render(onSubmit, { ...queue, queuedForEdit: [] })
    expect(document.body.textContent).not.toContain('the queued one')
    expect(document.body.textContent).toContain('And the peas')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('such an insert goes into the draft of a composer that takes its place, too', async () => {
    const onSubmit = vi.fn()
    const queue = {
      onEditQueued: vi.fn(),
      queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
      heldSends: { current: [] },
    }
    await render(onSubmit, queue)
    await edit('')
    await press('ArrowUp')
    await act(async () => setConnectionGone(true))
    await act(async () => insertIntoComposer('And the peas', { submit: true }))
    await act(async () => setConnectionGone(false))
    // The draft of another device was taken over: the composer starts anew.
    await render(onSubmit, { ...queue, initialText: 'mine' }, 'second')
    await act(async () => {})
    expect(document.body.textContent).toContain('And the peas')
    expect(document.body.textContent).toContain('mine')
    expect(onSubmit).not.toHaveBeenCalled()
  })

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
})
