// @vitest-environment jsdom
import {
  $createNodeSelection,
  $getSelection,
  $isRangeSelection,
  $nodesOfType,
  $selectAll,
  $setSelection,
  type LexicalEditor,
  REDO_COMMAND,
  UNDO_COMMAND,
} from 'lexical'
import { Composer } from './Composer'
import { AttachmentNode } from './lexical/AttachmentNode'
import { $selectedLetters, $selectLetters } from './lexical/letters'
import { describePlaces } from './place-cases.fixture'

// Lexical scrolls the caret into view; jsdom has no layout.
const nowhere = new DOMRect()
for (const prototype of [Range.prototype, Text.prototype, Element.prototype]) {
  Object.assign(prototype, { getBoundingClientRect: () => nowhere })
}

const editorOf = (dom: HTMLElement) =>
  (dom as unknown as { __lexicalEditor: LexicalEditor }).__lexicalEditor

describePlaces(Composer, {
  select(dom, from, to) {
    // Whoever sets a caret is in the box. jsdom puts it at the start of an
    // editor that gets the focus later; a browser keeps the one in there.
    dom.focus()
    editorOf(dom).update(() => $selectLetters(from, to), { discrete: true })
  },
  selection: (dom) =>
    editorOf(dom).getEditorState().read($selectedLetters) as [number, number],
  type: (dom, text) =>
    editorOf(dom).update(
      () => {
        const selection = $getSelection()
        if ($isRangeSelection(selection)) selection.insertText(text)
      },
      { discrete: true },
    ),
  undo: (dom) => editorOf(dom).dispatchCommand(UNDO_COMMAND, undefined),
  redo: (dom) => editorOf(dom).dispatchCommand(REDO_COMMAND, undefined),
  selectAll(dom) {
    dom.focus()
    editorOf(dom).update(() => void $selectAll(), { discrete: true })
  },
  selectChip(dom) {
    dom.focus()
    editorOf(dom).update(
      () => {
        const chip = $createNodeSelection()
        chip.add($nodesOfType(AttachmentNode)[0].getKey())
        $setSelection(chip)
      },
      { discrete: true },
    )
  },
  // A selected chip leaves this box no caret: the words go to the end.
  saidOnChip: 'see  now it!',
})
