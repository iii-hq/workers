// @vitest-environment jsdom
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isTextNode,
  createEditor,
  TextNode,
} from 'lexical'
import { expect, it, vi } from 'vitest'
import { holdLexicalPlace } from './place'

it('says so when the editor takes a write back', () => {
  const onError = vi.fn()
  const editor = createEditor({ onError })
  editor.setRootElement(document.createElement('div'))
  editor.update(
    () => {
      const line = $createParagraphNode().append($createTextNode('Check now'))
      $getRoot().append(line)
    },
    { discrete: true },
  )
  const place = holdLexicalPlace(editor)
  const off = editor.registerNodeTransform(TextNode, (node) => {
    if (node.getTextContent().includes('log')) throw new Error('refused')
  })
  expect(() => place.insert(' the log')).toThrow('did not take the text')
  expect(onError).toHaveBeenCalled()
  off()
  const words = place.insert(' it')
  expect(words.text()).toBe(' it')

  // A swap that is taken back leaves them followed, where they are by then.
  const again = editor.registerNodeTransform(TextNode, (node) => {
    if (node.getTextContent().includes('uh')) throw new Error('refused')
  })
  expect(() => words.replace(' uh it')).toThrow('did not take the text')
  again()
  editor.update(
    () => {
      const first = $getRoot().getFirstDescendant()
      if ($isTextNode(first)) first.spliceText(0, 0, 'So: ')
    },
    { discrete: true },
  )
  expect(words.text()).toBe(' it')
  words.replace(' uh it')
  expect(editor.read(() => $getRoot().getTextContent())).toBe(
    'So: Check now uh it',
  )
})
