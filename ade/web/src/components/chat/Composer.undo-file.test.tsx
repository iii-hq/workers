// @vitest-environment jsdom
import {
  $getRoot,
  $isElementNode,
  type LexicalEditor,
  type LexicalNode,
  UNDO_COMMAND,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'
import { AttachmentNode } from './lexical/AttachmentNode'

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
    editor().update(change)
    await later()
  })

function $chip(node: LexicalNode = $getRoot()): AttachmentNode | undefined {
  if (node instanceof AttachmentNode) return node
  if (!$isElementNode(node)) return undefined
  return node.getChildren().map($chip).find(Boolean)
}

it('stores a file again that an undo brings back', async () => {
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
        initialText="look"
        initialAttachments={[shot]}
      />,
    )
    await later()
  })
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
