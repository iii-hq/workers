// @vitest-environment jsdom

import { $createCodeNode } from '@lexical/code-core'
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $isRangeSelection,
  createEditor,
  type LexicalEditor,
} from 'lexical'
import { describe, expect, it } from 'vitest'
import { promptPieces } from '@/lib/attachments/placement'
import {
  $chipOffsetsInSelection,
  $createAttachmentNode,
  AttachmentNode,
} from './AttachmentNode'
import {
  $exportComposerMarkdownWithChips,
  $fillComposerMarkdown,
  COMPOSER_MARKDOWN_NODES,
} from './composer-markdown'
import {
  $attachmentIdsInDraft,
  $fillPromptWithChips,
  $insertPromptWithChips,
} from './paste-prompt'
import { SlashCommandNode } from './SlashCommandNode'

function headless(): LexicalEditor {
  return createEditor({
    namespace: 'test',
    nodes: [...COMPOSER_MARKDOWN_NODES, AttachmentNode, SlashCommandNode],
    onError(error) {
      throw error
    },
  })
}

const chip = (id: string) =>
  $createAttachmentNode({ id, name: `${id}.png`, type: 'image/png', size: 1 })

/** "compare [a] with [b]!" — chips inside and at the end of the words. */
function draft(editor: LexicalEditor) {
  editor.update(
    () => {
      const p = $createParagraphNode()
      p.append(
        $createTextNode('compare '),
        chip('a'),
        $createTextNode(' with '),
        chip('b'),
        $createTextNode('!'),
      )
      $getRoot().clear().append(p)
    },
    { discrete: true },
  )
}

function measure(editor: LexicalEditor) {
  return editor.getEditorState().read(() => $exportComposerMarkdownWithChips())
}

/** Paste `text` with chips at `offsets` (named c0, c1, …) at the caret. */
function paste(
  editor: LexicalEditor,
  text: string,
  offsets: Array<number | undefined>,
): boolean {
  let placed = false
  editor.update(
    () => {
      placed = $insertPromptWithChips(promptPieces(text, offsets), (i) => ({
        id: `c${i}`,
        name: `c${i}.png`,
        type: 'image/png',
      }))
    },
    { discrete: true },
  )
  return placed
}

describe('chip places in the composer', () => {
  it('measures each chip in the markdown a send carries', () => {
    const editor = headless()
    draft(editor)
    expect(measure(editor)).toEqual({
      text: 'compare  with !',
      chips: [
        { id: 'a', offset: 8 },
        { id: 'b', offset: 14 },
      ],
    })
  })

  it('measures each chip in the plain text a copy writes', () => {
    const editor = headless()
    draft(editor)
    let result: unknown
    editor.update(() => {
      const root = $getRoot()
      const first = root.getFirstDescendant()
      const last = root.getLastDescendant()
      if (!first || !last) throw new Error('empty draft')
      // From inside "compare " to the end.
      const selection = root.select(0, 1)
      selection.anchor.set(first.getKey(), 3, 'text')
      selection.focus.set(last.getKey(), 1, 'text')
      result = {
        text: selection.getTextContent(),
        offsets: Object.fromEntries($chipOffsetsInSelection(selection) ?? []),
      }
    })
    expect(result).toEqual({ text: 'pare  with !', offsets: { a: 5, b: 11 } })
  })

  it('pastes the words with each chip back in its place', () => {
    const editor = headless()
    editor.update(() => $getRoot().selectEnd(), { discrete: true })
    expect(paste(editor, 'compare  with !', [8, 14])).toBe(true)
    expect(measure(editor)).toEqual({
      text: 'compare  with !',
      chips: [
        { id: 'c0', offset: 8 },
        { id: 'c1', offset: 14 },
      ],
    })
  })

  it('pastes at the caret, among words already there', () => {
    const editor = headless()
    editor.update(
      () => {
        const words = $createTextNode('ab')
        $getRoot().clear().append($createParagraphNode().append(words))
        words.select(1, 1)
      },
      { discrete: true },
    )
    paste(editor, 'XY', [1])
    expect(measure(editor)).toEqual({
      text: 'aXYb',
      chips: [{ id: 'c0', offset: 2 }],
    })
  })

  it('keeps the places through markdown pasted into an empty line', () => {
    const editor = headless()
    editor.update(
      () => {
        const p = $createParagraphNode()
        $getRoot().clear().append(p)
        p.select()
      },
      { discrete: true },
    )
    const text = 'see\n- one \n- two'
    paste(editor, text, [10, text.length])
    expect(measure(editor)).toEqual({
      text,
      chips: [
        { id: 'c0', offset: 10 },
        { id: 'c1', offset: text.length },
      ],
    })
    expect(
      editor.getEditorState().read(() => $getRoot().getChildrenSize()),
    ).toBe(2)
  })

  it('puts a chip with no place where the paste begins', () => {
    const editor = headless()
    editor.update(() => $getRoot().selectEnd(), { discrete: true })
    paste(editor, 'hello', [undefined, 5])
    expect(measure(editor).chips).toEqual([
      { id: 'c0', offset: 0 },
      { id: 'c1', offset: 5 },
    ])
  })

  it('leaves a caret in a code block to the plain paste', () => {
    const editor = headless()
    editor.update(
      () => {
        const code = $createCodeNode()
        code.append($createTextNode('x'))
        $getRoot().clear().append(code)
        code.selectEnd()
      },
      { discrete: true },
    )
    expect(paste(editor, 'hi', [1])).toBe(false)
    expect(
      editor.getEditorState().read(() => [...$attachmentIdsInDraft()]),
    ).toEqual([])
    editor.getEditorState().read(() => {
      expect($isRangeSelection($getSelection())).toBe(true)
    })
  })
})

describe('$fillPromptWithChips', () => {
  const file = (offset: number) => ({
    id: 'a',
    name: 'a.png',
    type: 'image/png',
    size: 1,
    offset,
  })
  const fill = (text: string, offset: number) => {
    const editor = headless()
    editor.update(() => $fillPromptWithChips(text, [file(offset)]), {
      discrete: true,
    })
    return {
      ...measure(editor),
      blocks: editor.getEditorState().read(() =>
        $getRoot()
          .getChildren()
          .map((block) => block.getType()),
      ),
    }
  }

  it('puts a chip back inside the words', () => {
    expect(fill('compare with that', 8)).toMatchObject({
      text: 'compare with that',
      chips: [{ id: 'a', offset: 8 }],
    })
  })

  it('a skill at the end of one line is one again', () => {
    const editor = headless()
    const text = 'compare  with /skill:tidy'
    editor.update(() => $fillPromptWithChips(text, [file(8)]), {
      discrete: true,
    })
    expect(measure(editor)).toMatchObject({
      text,
      chips: [{ id: 'a', offset: 8 }],
    })
    const last = editor
      .getEditorState()
      .read(() => $getRoot().getLastDescendant()?.getType())
    const filled = headless()
    filled.update(() => $fillComposerMarkdown(text), { discrete: true })
    expect(last).not.toBe('text')
    expect(last).toBe(
      filled
        .getEditorState()
        .read(() => $getRoot().getLastDescendant()?.getType()),
    )
  })

  it.each([
    ['in front of', 0],
    ['behind', '```js\nlet a\n```'.length],
  ])('a chip %s a code block leaves the block whole', (_where, offset) => {
    const text = '```js\nlet a\n```\nplease fix'
    const filled = fill(text, offset)
    expect(filled.text.trim()).toBe(text)
    expect(filled.blocks).toContain('code')
    expect(filled.chips.map((c) => c.id)).toEqual(['a'])
  })
})
