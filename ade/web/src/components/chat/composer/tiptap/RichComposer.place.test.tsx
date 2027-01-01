// @vitest-environment jsdom
import type { Editor } from '@tiptap/core'
import { NodeSelection, TextSelection } from '@tiptap/pm/state'
import { describePlaces, type EditorDriver } from '../../place-cases.fixture'
import { RichComposerFromProps } from './like-classic/props.fixture'
import { COMPOSER_ATTACHMENT_NODE } from './nodes'

// ProseMirror measures the caret; jsdom has no layout.
const nowhere = new DOMRect()
for (const prototype of [Range.prototype, Element.prototype]) {
  Object.assign(prototype, {
    getClientRects: () => [nowhere],
    getBoundingClientRect: () => nowhere,
  })
}

Object.assign(document, { elementFromPoint: () => null })

const editorOf = (dom: HTMLElement) =>
  (dom as unknown as { editor: Editor }).editor
const letters = (editor: Editor, to: number) =>
  editor.state.doc.textBetween(0, to, '\n', '\uFFFC').length

/** The first place in a line with that many letters before it. */
function placeAt(editor: Editor, count: number): number {
  const { doc } = editor.state
  for (let at = 0; at <= doc.content.size; at += 1) {
    if (doc.resolve(at).parent.isTextblock && letters(editor, at) === count) {
      return at
    }
  }
  throw new Error(`no place ${count}`)
}

const driver: EditorDriver = {
  select(dom, from, to = from) {
    const editor = editorOf(dom)
    // Whoever sets a caret is in the box.
    editor.view.focus()
    editor.view.dispatch(
      editor.state.tr.setSelection(
        TextSelection.create(
          editor.state.doc,
          placeAt(editor, from),
          placeAt(editor, to),
        ),
      ),
    )
  },
  selection(dom) {
    const editor = editorOf(dom)
    const { from, to } = editor.state.selection
    return [letters(editor, from), letters(editor, to)]
  },
  type(dom, text) {
    const editor = editorOf(dom)
    editor.view.dispatch(editor.state.tr.insertText(text))
  },
  undo: (dom) => editorOf(dom).commands.undo(),
  redo: (dom) => editorOf(dom).commands.redo(),
  nest: (dom) =>
    void dom.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Tab',
        bubbles: true,
        cancelable: true,
      }),
    ),
  bold(dom) {
    const { state, view } = editorOf(dom)
    const { from, to } = state.selection
    view.dispatch(state.tr.addMark(from, to, state.schema.marks.bold.create()))
  },
  selectAll: (dom) => editorOf(dom).commands.selectAll(),
  selectChip(dom) {
    const { view } = editorOf(dom)
    view.focus()
    // Outside its box, so ProseMirror sets no caret: only the button is held.
    dom.dispatchEvent(new MouseEvent('mousedown', { clientX: 99, clientY: 99 }))
    const { state } = view
    state.doc.descendants((node, at) => {
      if (node.type.name !== COMPOSER_ATTACHMENT_NODE) return
      view.dispatch(state.tr.setSelection(NodeSelection.create(state.doc, at)))
    })
    window.dispatchEvent(new MouseEvent('mouseup'))
  },
  saidOnChip: 'see  it! now',
}

describePlaces(RichComposerFromProps as never, driver)
