// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Editor } from '@tiptap/core'
import { Node as ProseMirrorNode } from '@tiptap/pm/model'
import { EditorState, TextSelection } from '@tiptap/pm/state'
import StarterKit from '@tiptap/starter-kit'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { ComposerCodeBlockExtension } from './block-extensions'
import { caretTakesMarksBefore, stepCaretAcrossStyledEdge } from './caret'
import { schema, stubAtom } from './editor-schema.fixture'
import { buildDocJson } from './from-markdown'
import {
  ComposerBoldExtension,
  ComposerCodeExtension,
  ComposerItalicExtension,
  ComposerStrikeExtension,
  surroundSelectionWithMark,
} from './inline-marks'
import {
  ComposerMarkdownSourceExtension,
  markdownSourceKey,
} from './markdown-source'
import * as sourceRegions from './markdown-source-regions'
import { serializeEditorDoc, serializeSelection } from './to-markdown'
import { COMPOSER_TOKEN_NODE } from './tokens'

describe('caret stops at styled edges', () => {
  function stateAt(value: string, pmPos: number) {
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    return EditorState.create({
      doc,
      selection: TextSelection.create(doc, pmPos),
    })
  }

  function typed(state: EditorState, text: string) {
    return serializeEditorDoc(state.apply(state.tr.insertText(text)).doc).value
  }

  it('lets the caret step out in front of bold that starts the line', () => {
    const inside = stateAt('**bold** tail', 1)
    expect(caretTakesMarksBefore(inside)).toBe(false)
    expect(typed(inside, 'x')).toBe('**xbold** tail')

    const step = stepCaretAcrossStyledEdge(inside, -1)
    expect(step).not.toBeNull()
    const outside = inside.apply(step!)
    expect(caretTakesMarksBefore(outside)).toBe(true)
    expect(typed(outside, 'x')).toBe('x**bold** tail')
    expect(stepCaretAcrossStyledEdge(outside, -1)).toBeNull()

    const back = outside.apply(stepCaretAcrossStyledEdge(outside, 1)!)
    expect(typed(back, 'x')).toBe('**xbold** tail')
  })

  it('lets the caret step out after bold that ends the line', () => {
    const inside = stateAt('head **bold**', 10)
    expect(caretTakesMarksBefore(inside)).toBe(true)
    expect(typed(inside, 'x')).toBe('head **boldx**')
    expect(stepCaretAcrossStyledEdge(inside, -1)).toBeNull()

    const outside = inside.apply(stepCaretAcrossStyledEdge(inside, 1)!)
    expect(caretTakesMarksBefore(outside)).toBe(false)
    expect(typed(outside, 'x')).toBe('head **bold**x')
  })
})

describe('inline code entry', () => {
  function editorFor(block = 'paragraph', mark?: string) {
    const editor = new Editor({
      element: null,
      extensions: [
        StarterKit.configure({
          bold: false,
          code: false,
          codeBlock: false,
          italic: false,
          strike: false,
          trailingNode: false,
        }),
        ComposerBoldExtension,
        ComposerItalicExtension,
        ComposerStrikeExtension,
        ComposerCodeExtension,
        ComposerCodeBlockExtension,
        stubAtom(COMPOSER_TOKEN_NODE, {
          kind: { default: '' },
          source: { default: '' },
        }),
      ],
      content: { type: 'doc', content: [{ type: block }] },
    })
    // Unmounted editors need the same plugins that Tiptap installs on mount.
    editor.view.updateState(
      editor.state.reconfigure({ plugins: editor.extensionManager.plugins }),
    )
    if (mark) editor.commands.setMark(mark)
    onTestFinished(() => editor.destroy())
    return editor
  }

  function type(editor: Editor, text: string) {
    for (const ch of text) {
      const { from, to } = editor.state.selection
      const insert = () => editor.state.tr.insertText(ch, from, to)
      const handled = editor.state.plugins.some((plugin) =>
        plugin.props.handleTextInput?.call(
          plugin,
          editor.view,
          from,
          to,
          ch,
          insert,
        ),
      )
      if (!handled) editor.view.dispatch(insert())
    }
  }

  const chip = {
    type: COMPOSER_TOKEN_NODE,
    attrs: { kind: 'file', source: '#file(README.md)' },
  }
  it.each([
    ['inside', [{ type: 'text', text: 'foo`bar' }], '``foo`bar``'],
    ['at the edges', [{ type: 'text', text: '`users`' }], '`` `users` ``'],
    ['two at once', [{ type: 'text', text: 'a``b' }], '`a``b`'],
    [
      'after a chip',
      [{ type: 'text', text: 'see ' }, chip, { type: 'text', text: ' a`b' }],
      '``see #file(README.md) a`b``',
    ],
  ])(
    'keeps backticks %s when the words become code',
    (_, content, expected) => {
      const editor = editorFor()
      editor.chain().insertContent(content).selectAll().toggleCode().run()
      const { doc, selection } = editor.state
      expect(serializeEditorDoc(doc).value).toBe(expected)
      expect(serializeSelection(doc, selection.from, selection.to)).toBe(
        expected,
      )
      const again = ProseMirrorNode.fromJSON(schema, buildDocJson(expected))
      expect(serializeEditorDoc(again).value).toBe(expected)
    },
  )

  it.each(['prefix '])(
    'formats a filled pair after %j, leaves following text plain, and keeps the normal input rule',
    (prefix) => {
      const editor = editorFor()
      if (prefix === '#file(README.md)') {
        editor.commands.insertContent({
          type: COMPOSER_TOKEN_NODE,
          attrs: { path: 'README.md', source: prefix },
        })
      } else {
        type(editor, prefix)
      }
      const offset = editor.state.selection.from - 1
      type(editor, '``')
      editor.commands.setTextSelection(offset + 2)
      type(editor, 'hello world')
      expect(serializeEditorDoc(editor.state.doc).value).toBe(
        `${prefix}\`hello world\``,
      )
      expect(editor.state.doc.firstChild?.lastChild?.marks).toEqual([])

      editor.commands.setTextSelection(offset + 14)
      expect(editor.state.doc.textContent).toBe(
        `${prefix === '#file(README.md)' ? '' : prefix}hello world`,
      )
      expect(serializeEditorDoc(editor.state.doc).value).toBe(
        `${prefix}\`hello world\``,
      )
      type(editor, ' next `typed`')
      expect(serializeEditorDoc(editor.state.doc).value).toBe(
        `${prefix}\`hello world\` next \`typed\``,
      )
      const formatted = editor.state.doc.toJSON()
      let undos = 0
      while (editor.commands.undo()) undos += 1
      expect(undos).toBeGreaterThan(0)
      expect(serializeEditorDoc(editor.state.doc).value).toBe('')
      for (let i = 0; i < undos; i += 1)
        expect(editor.commands.redo()).toBe(true)
      expect(editor.state.doc.toJSON()).toEqual(formatted)
    },
  )

  it.each([
    [
      'formats a pair',
      'do ',
      [
        { type: 'text', text: 'do ' },
        { type: 'text', marks: [{ type: 'code' }], text: 'xyz' },
      ],
    ],
  ])('%s whose backticks came from a dead key', (_name, prefix, content) => {
    const editor = editorFor()
    type(editor, prefix)
    editor.view.dispatch(
      editor.state.tr.insertText('`').setMeta('composition', 1),
    )
    editor.view.dispatch(
      editor.state.tr.insertText('`').setMeta('composition', 2),
    )
    editor.commands.setTextSelection(prefix.length + 2)
    type(editor, 'xyz')
    expect(editor.state.doc.textContent).toBe(`${prefix}\`xyz\``)

    editor.commands.setTextSelection(prefix.length + 6)
    expect(editor.state.doc.firstChild?.toJSON().content).toEqual(content)
  })

  function marked(editor: Editor, name: string) {
    const text: string[] = []
    editor.state.doc.descendants((node) => {
      if (node.isText && node.marks.some((mark) => mark.type.name === name)) {
        text.push(node.text ?? '')
      }
    })
    return text
  }

  /** Types `text` into a backtick pair and steps the caret out so it formats. */
  function typeCode(editor: Editor, text: string) {
    const offset = editor.state.selection.from
    type(editor, '``')
    editor.commands.setTextSelection(offset + 1)
    type(editor, text)
    editor.commands.setTextSelection(offset + text.length + 2)
    expect(marked(editor, 'code')).toContain(text)
  }

  it.each([{ mark: 'bold', open: '**' }])(
    'keeps a $mark delimiter inside an earlier code span literal',
    ({ mark, open }) => {
      const editor = editorFor()
      typeCode(editor, `${open}foo`)
      type(editor, ` bar \`${open}`)
      expect(serializeEditorDoc(editor.state.doc).value).toBe(
        `\`${open}foo\` bar \`${open}`,
      )
      expect(marked(editor, mark)).toEqual([])
      expect(marked(editor, 'code')).toEqual([`${open}foo`])
    },
  )

  it.each(['use __dirname and __filename', 'open __init__.py now'])(
    'keeps typed double underscores literal in %j',
    (input) => {
      const editor = editorFor()
      type(editor, input)
      expect(serializeEditorDoc(editor.state.doc).value).toBe(input)
      expect(marked(editor, 'bold')).toEqual([])
    },
  )

  it.each([
    're: *.ts and *.tsx x',
    '2 * 3 * 4',
    '**kwargs and **opts',
    'x ~~ y ~~ z',
    '*a *b',
  ])('keeps typed delimiters beside spaces literal in %j', (input) => {
    const editor = editorFor()
    type(editor, input)
    expect(serializeEditorDoc(editor.state.doc).value).toBe(input)
  })

  it.each([
    ['a *b* c', 'italic', 'b'],
    ['**two words**', 'bold', 'two words'],
    ['~~gone~~', 'strike', 'gone'],
  ])('still formats typed %j', (input, mark, text) => {
    const editor = editorFor()
    type(editor, input)
    expect(marked(editor, mark)).toEqual([text])
  })
})

describe('surroundSelectionWithMark', () => {
  it.each([
    ['`', 'hello', 'say `hello` now'],
    ['*', 'hello', 'say *hello* now'],
  ])(
    'formats a selection with %s like typed markers (%j)',
    (marker, selected, expected) => {
      const doc = schema.node('doc', null, [
        schema.node('paragraph', null, schema.text(`say ${selected} now`)),
      ])
      const to = 5 + selected.length
      const state = EditorState.create({
        doc,
        selection: TextSelection.create(doc, 5, to),
      })
      const tr = surroundSelectionWithMark(state, 5, to, marker)
      expect(tr).not.toBeNull()
      const formatted = state.apply(tr!)
      const typed = ProseMirrorNode.fromJSON(schema, buildDocJson(expected))
      expect(formatted.doc.eq(typed)).toBe(true)
      expect(serializeEditorDoc(formatted.doc).value).toBe(expected)
      expect(
        formatted.doc.textBetween(
          formatted.selection.from,
          formatted.selection.to,
        ),
      ).toBe(selected)
    },
  )
})

describe('Markdown source scans', () => {
  function editorFor(value: string) {
    const editor = new Editor({
      element: null,
      extensions: [
        StarterKit.configure({ trailingNode: false }),
        ComposerMarkdownSourceExtension,
      ],
      content: buildDocJson(value),
    })
    editor.view.updateState(
      editor.state.reconfigure({ plugins: editor.extensionManager.plugins }),
    )
    onTestFinished(() => editor.destroy())
    return editor
  }

  it('does not scan the document while typing away from styled text', () => {
    const editor = editorFor(`${'plain\n'.repeat(80)}**bold**`)
    const regions = vi.spyOn(sourceRegions, 'sourceRegions')
    const styles = vi.spyOn(sourceRegions, 'collectStyledRanges')
    try {
      editor.view.dispatch(editor.state.tr.insertText('x', 1))
      expect(editor.state.doc.firstChild?.textContent).toBe('xplain')
      expect(regions).not.toHaveBeenCalled()
      expect(styles).not.toHaveBeenCalled()
    } finally {
      regions.mockRestore()
      styles.mockRestore()
    }
  })

  it('still reveals styled text at the caret and collapses it when the caret leaves', () => {
    const editor = editorFor('plain\n**bold**')
    editor.commands.setTextSelection(9)
    expect(editor.state.doc.lastChild?.textContent).toBe('**bold**')
    expect(markdownSourceKey.getState(editor.state)?.hasSource).toBe(true)
    editor.commands.setTextSelection(1)
    expect(editor.state.doc.lastChild?.textContent).toBe('bold')
    expect(serializeEditorDoc(editor.state.doc).value).toBe('plain\n**bold**')
    expect(markdownSourceKey.getState(editor.state)?.hasSource).toBe(false)
  })
})
