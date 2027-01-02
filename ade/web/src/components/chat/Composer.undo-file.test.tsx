// @vitest-environment jsdom
import {
  $createParagraphNode,
  $getRoot,
  $isElementNode,
  type LexicalEditor,
  type LexicalNode,
  UNDO_COMMAND,
} from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'
import { $createAttachmentNode, AttachmentNode } from './lexical/AttachmentNode'

/** A file taken out of a draft and brought back with an undo. */

const shot: Attachment = {
  id: 'shot',
  name: 'shot.png',
  type: 'image/png',
  size: 3,
  file: new File(['abc'], 'shot.png', { type: 'image/png' }),
  attachmentId: 'a_shot',
}

let root: Root
const onAttachmentsChange = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Object.assign(Range.prototype, { getBoundingClientRect: () => new DOMRect() })
  onAttachmentsChange.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const editor = () =>
  (
    document.querySelector('[contenteditable="true"]') as HTMLElement & {
      __lexicalEditor: LexicalEditor
    }
  ).__lexicalEditor
const later = () => new Promise((resolve) => setTimeout(resolve, 20))
const edit = (change: () => void) =>
  act(async () => {
    editor().update(change, { discrete: true })
    await later()
  })

const $text = () =>
  editor()
    .getEditorState()
    .read(() => $getRoot().getTextContent())

function $chip(node: LexicalNode = $getRoot()): AttachmentNode | undefined {
  if (node instanceof AttachmentNode) return node
  if (!$isElementNode(node)) return undefined
  return node.getChildren().map($chip).find(Boolean)
}

const render = (props: Partial<ComponentProps<typeof Composer>> = {}) =>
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
        onSubmit={vi.fn()}
        onAttachmentsChange={onAttachmentsChange}
        initialText="look"
        initialAttachments={[shot]}
        {...props}
      />,
    )
    await later()
  })

const press = (key: string) =>
  act(async () => {
    document.querySelector('[contenteditable="true"]')?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: key,
        keyCode: key === 'Enter' ? 13 : 38,
        bubbles: true,
        cancelable: true,
      }),
    )
  })

it('stores a file again that an undo brings back', async () => {
  await render()
  await edit(() => $getRoot().selectEnd().insertText(' here'))
  await edit(() => $chip()?.remove())
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([], { reason: 'remove' })
  await act(async () => {
    editor().dispatchCommand(UNDO_COMMAND, undefined)
    await later()
  })
  // The removal released its stored copy, so the old id points at nothing.
  const { attachmentId, ...unstored } = shot
  expect(attachmentId).toBe('a_shot')
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([unstored], {
    reason: 'attach',
  })
})

// Prevents: an edited message of the queue with a file that is gone.
it('stores it again in a queued message, too', async () => {
  const onEditQueued = vi.fn()
  await render({
    initialText: '',
    queuedForEdit: [{ id: 'q', text: 'later', attachments: [] }],
    onEditQueued,
    onReserveQueued: async () => true,
  })
  await edit(() => $chip()?.remove())
  await edit(() =>
    $getRoot().clear().append($createParagraphNode()).selectEnd(),
  )
  await press('ArrowUp')
  expect($text()).toBe('later')
  await edit(() =>
    $getRoot()
      .selectEnd()
      .insertNodes([$createAttachmentNode(shot)]),
  )
  await press('Enter')
  const { attachmentId, ...unstored } = shot
  expect(attachmentId).toBe('a_shot')
  expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('q', {
    text: 'later',
    attachments: [{ ...unstored, offset: 5 }],
  })
})

it('stores one of a queued message again that comes back to the draft', async () => {
  await render({
    initialText: '',
    initialAttachments: [],
    queuedForEdit: [{ id: 'q', text: 'later', attachments: [shot] }],
    onEditQueued: vi.fn(),
    onReserveQueued: async () => true,
  })
  await press('ArrowUp')
  await edit(() => $chip()?.remove())
  await press('Enter')
  await edit(() =>
    $getRoot()
      .selectEnd()
      .insertNodes([$createAttachmentNode(shot)]),
  )
  const { attachmentId, ...unstored } = shot
  expect(attachmentId).toBe('a_shot')
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([unstored], {
    reason: 'attach',
  })
})
