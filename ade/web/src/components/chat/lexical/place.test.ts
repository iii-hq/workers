// @vitest-environment jsdom
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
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
  expect(place.insert(' it').text()).toBe(' it')
})
