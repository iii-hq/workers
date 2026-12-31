// @vitest-environment jsdom
import { $nodesOfType, type LexicalEditor, UNDO_COMMAND } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'
import { AttachmentNode } from './lexical/AttachmentNode'

/** A file a page adds again while its older copy is still in the draft. */

let root: Root
const onAttachmentsChange = vi.fn<(next: Attachment[]) => void>()

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onAttachmentsChange.mockReset()
  // jsdom has none; undo puts the caret back with it.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render()
})

async function render(queue: Partial<ComponentProps<typeof Composer>> = {}) {
  await act(async () => {
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        onAttachmentsChange={onAttachmentsChange}
        {...queue}
      />,
    )
    await later()
  })
}
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const box = () =>
  document.querySelector<HTMLElement & { __lexicalEditor: LexicalEditor }>(
    '[contenteditable="true"]',
  )
const later = () => new Promise((resolve) => setTimeout(resolve, 100))
const add = (text: string, source?: string, name = 'a/config.json') =>
  act(async () => {
    const file = new File([text], name, { type: 'text/plain' })
    attachToComposer([file], undefined, source ? [source] : undefined)
    await later()
  })
const write = (text: string) =>
  act(async () => {
    insertIntoComposer(text, { inline: true })
    await later()
  })
const held = () =>
  Promise.all(
    (onAttachmentsChange.mock.lastCall?.[0] ?? []).map((a) => a.file?.text()),
  )

it('puts the newer copy where the older one stood, and undo brings that back', async () => {
  await add('old', 'ide:/one/a/config.json')
  await write('like this')
  const before = box()?.textContent
  await add('new', 'ide:/one/a/config.json')
  expect(await held()).toEqual(['new'])
  expect(box()?.textContent).toBe(before)
  await act(async () => {
    box()?.__lexicalEditor.dispatchCommand(UNDO_COMMAND, undefined)
    await later()
  })
  expect(await held()).toEqual(['old'])
})

it('keeps the last of two reads, whichever is done first', async () => {
  const source = 'ide:/one/a/config.json'
  await add('one', source)
  let finish = () => {}
  const read = new Promise<void>((resolve) => {
    finish = resolve
  })
  const slow = new File(['two'], 'a/config.json', { type: 'text/plain' })
  slow.arrayBuffer = async () => {
    await read
    return new TextEncoder().encode('two').buffer
  }
  await act(async () => {
    attachToComposer([slow], undefined, [source])
    await later()
  })
  await add('six', source)
  // The later one is read, and waits for its turn.
  expect(await held()).toEqual(['one'])
  await act(async () => {
    finish()
    await vi.waitFor(async () => expect(await held()).toEqual(['six']))
    await later()
  })
  expect(await held()).toEqual(['six'])
  await act(async () => {
    const twice = ['old', 'new'].map((text) => new File([text], 'b.txt'))
    attachToComposer(twice, undefined, ['ide:/b.txt', 'ide:/b.txt'])
    await later()
  })
  expect(await held()).toEqual(['six', 'new'])
})

it('leaves the draft alone when nothing changed in the file', async () => {
  await add('same', 'ide:/one/a/config.json')
  const calls = onAttachmentsChange.mock.calls.length
  await add('same', 'ide:/one/a/config.json')
  expect(onAttachmentsChange).toHaveBeenCalledTimes(calls)
})

it('goes by the file, not by its name', async () => {
  // Two projects, two pages, and one dropped in by hand: all of one name.
  await add('one', 'ide:/one/a/config.json')
  await add('two', 'ide:/two/a/config.json')
  await add('three', 'storage:/one/a/config.json')
  await add('hand')
  await add('hand again')
  expect(await held()).toEqual(['one', 'two', 'three', 'hand', 'hand again'])
})

it.each(['replaced', 'deleted'])(
  'keeps what is stored of a queued message when its %s chip comes back',
  async (how) => {
    const onEditQueued = vi.fn()
    const source = 'ide:/one/a/config.json'
    const file = new File(['old'], 'a/config.json', { type: 'text/plain' })
    const chip = {
      id: 'c1',
      name: file.name,
      size: file.size,
      type: file.type,
      file,
      source,
      attachmentId: 'stored',
    }
    const queuedForEdit = [{ id: 'q1', text: 'look', attachments: [chip] }]
    await render({
      onEditQueued,
      queuedForEdit,
      editQueuedRequest: { id: 'q1', nonce: 1 },
    })
    if (how === 'replaced') await add('new', source)
    else
      await act(async () => {
        box()?.__lexicalEditor.update(() => {
          for (const node of $nodesOfType(AttachmentNode)) node.remove()
        })
        await later()
      })
    await act(async () => {
      box()?.__lexicalEditor.dispatchCommand(UNDO_COMMAND, undefined)
      await later()
    })
    await act(async () => {
      const enter = { key: 'Enter', code: 'Enter', keyCode: 13 }
      box()?.dispatchEvent(
        new KeyboardEvent('keydown', {
          ...enter,
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    expect(onEditQueued).toHaveBeenCalledOnce()
    const [id, edit] = onEditQueued.mock.calls[0]
    expect(id).toBe('q1')
    expect(edit.attachments).toMatchObject([
      { id: 'c1', attachmentId: 'stored' },
    ])
  },
)
