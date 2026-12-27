// @vitest-environment jsdom

import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  createEditor,
} from 'lexical'
import { describe, expect, it } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  $createAttachmentNode,
  $pictureNumber,
  AttachmentNode,
} from './AttachmentNode'

const file = (id: string, type = 'image/png'): Attachment => ({
  id,
  name: 'image.png',
  size: 1,
  type,
})

describe('$pictureNumber', () => {
  it('counts the pictures of the draft from its start', () => {
    // Added first, but the other picture was put in front of it.
    const [second, first] = [file('second'), file('first')]
    const notes = { ...file('notes', 'text/plain'), name: 'notes.txt' }
    const byId = new Map([second, first, notes].map((a) => [a.id, a]))
    const editor = createEditor({
      nodes: [AttachmentNode],
      onError(error) {
        throw error
      },
    })
    editor.update(
      () => {
        const [one, two] = [$createParagraphNode(), $createParagraphNode()]
        one.append(
          $createAttachmentNode(notes),
          $createTextNode('make '),
          $createAttachmentNode(first),
          // The same picture again counts once.
          $createAttachmentNode(first),
        )
        two.append($createTextNode('like '), $createAttachmentNode(second))
        $getRoot().clear().append(one, two)
      },
      { discrete: true },
    )
    const number = (id: string) =>
      editor.getEditorState().read(() => $pictureNumber(id, byId))
    expect(['first', 'second', 'notes', 'gone'].map(number)).toEqual([
      1, 2, 0, 0,
    ])
  })
})
