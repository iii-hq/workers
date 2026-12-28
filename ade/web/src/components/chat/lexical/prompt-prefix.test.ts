// @vitest-environment jsdom
import {
  $createLineBreakNode,
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $isRangeSelection,
  createEditor,
  type LexicalEditor,
} from 'lexical'
import { beforeEach, expect, it } from 'vitest'
import { $createAttachmentNode, AttachmentNode } from './AttachmentNode'
import {
  $exportComposerMarkdown,
  $fillComposerMarkdown,
  COMPOSER_MARKDOWN_NODES,
} from './composer-markdown'
import { $setPromptPrefix } from './prompt-prefix'

const WORDS = ['ultrathink']
let editor: LexicalEditor
beforeEach(() => {
  editor = createEditor({
    nodes: [...COMPOSER_MARKDOWN_NODES, AttachmentNode],
    onError: (error) => {
      throw error
    },
  })
  editor.setRootElement(document.createElement('div'))
})
const run = <T>(work: () => T): T => {
  let result: T | undefined
  editor.update(
    () => {
      result = work()
    },
    { discrete: true },
  )
  return result as T
}
const written = (word: string | null) => {
  run(() => $setPromptPrefix(word, WORDS))
  return run(() => $exportComposerMarkdown())
}

// Prevents: the caret jumps away from the word the person was writing.
it('leaves the caret where it was in the words', () => {
  run(() => {
    $fillComposerMarkdown('fix the build')
    $getRoot().getAllTextNodes()[0].select(3, 3)
  })
  const caret = () =>
    run(() => {
      const selection = $getSelection()
      if (!$isRangeSelection(selection)) return null
      const { anchor } = selection
      return anchor.getNode().getTextContent().slice(0, anchor.offset)
    })
  expect(written('ultrathink')).toBe('Ultrathink:\nfix the build')
  expect(caret()).toBe('fix')
  expect(written(null)).toBe('fix the build')
  expect(caret()).toBe('fix')
})

// Prevents: a prefix typed by hand, or in front of a list, can't be taken away.
it.each([
  ['ultrathink: fix it', 'fix it'],
  ['Ultrathink:\n\nfix it', 'fix it'],
  ['Ultrathink:\n- one\n- two', '- one\n- two'],
  ['Ultrathink:', ''],
  ['fix it', 'fix it'],
  ['- Ultrathink: one', '- Ultrathink: one'],
])('takes it out of %j', (draft, rest) => {
  run(() => $fillComposerMarkdown(draft))
  expect(written(null)).toBe(rest)
})

// Prevents: the first letter behind a line break goes with the prefix, and a file
// behind it with the blanks around it.
it('takes no more than the prefix where breaks and files stand behind it', () => {
  const plan = { id: 'plan', name: 'plan.txt', type: 'text/plain', size: 1 }
  const line = (...parts: (string | null)[]) =>
    run(() => {
      const paragraph = $createParagraphNode()
      for (const part of parts)
        paragraph.append(
          part === null
            ? $createAttachmentNode(plan)
            : part === '\n'
              ? $createLineBreakNode()
              : $createTextNode(part),
        )
      $getRoot().clear().append(paragraph)
    })
  const kinds = () =>
    run(() =>
      $getRoot()
        .getFirstChildOrThrow<ReturnType<typeof $createParagraphNode>>()
        .getChildren()
        .map((node) => node.getTextContent() || node.getType()),
    )
  line('Ultrathink:', '\n', 'fix it')
  expect(written(null)).toBe('fix it')
  const file = run(() => $createAttachmentNode(plan).getType())
  line('Ultrathink: ', null, ' what is this')
  written(null)
  expect(kinds()).toEqual([file, ' what is this'])
  line(null, 'Ultrathink: what is this')
  written(null)
  expect(kinds()).toEqual([file, 'what is this'])
})
