// @vitest-environment jsdom
import { getSchema, Node } from '@tiptap/core'
import { Document } from '@tiptap/extension-document'
import { Paragraph } from '@tiptap/extension-paragraph'
import { Text } from '@tiptap/extension-text'
import { Fragment } from '@tiptap/pm/model'
import { EditorState } from '@tiptap/pm/state'
import { createEditor } from 'lexical'
import { describe, expect, it } from 'vitest'
import {
  $exportComposerMarkdown,
  $fillComposerMarkdown,
  COMPOSER_MARKDOWN_NODES,
} from '@/components/chat/lexical/composer-markdown'
import { FileMentionNode } from '@/components/chat/lexical/FileMentionNode'
import { FunctionMentionNode } from '@/components/chat/lexical/FunctionMentionNode'
import { SlashCommandNode } from '@/components/chat/lexical/SlashCommandNode'
import {
  ComposerBlockExtensions,
  ComposerCodeBlockExtension,
  ComposerListExtensions,
  ComposerTaskItemExtension,
  ComposerTaskListExtension,
} from './block-extensions'
import {
  ComposerBoldExtension,
  ComposerCodeExtension,
  ComposerItalicExtension,
  ComposerStrikeExtension,
} from './inline-marks'
import { draftText, openDraft } from './opened-draft'
import { COMPOSER_TOKEN_NODE } from './tokens'

const schema = getSchema([
  Document,
  Paragraph,
  Text,
  ComposerBoldExtension,
  ComposerItalicExtension,
  ComposerStrikeExtension,
  ComposerCodeExtension,
  ComposerTaskListExtension,
  ComposerTaskItemExtension,
  ComposerCodeBlockExtension,
  ...ComposerListExtensions,
  ...ComposerBlockExtensions,
  Node.create({ name: 'hardBreak', group: 'inline', inline: true }),
  Node.create({
    name: COMPOSER_TOKEN_NODE,
    group: 'inline',
    inline: true,
    atom: true,
    addAttributes: () => ({ kind: { default: '' }, source: { default: '' } }),
  }),
])

/** Open a draft in the TipTap engine and save it again, nothing typed. */
function throughTiptap(draft: string): string {
  const opened = openDraft(schema, draft)
  opened.doc.check()
  return draftText(opened.doc, opened)
}

/** Open a draft, add a line before or after everything, and save it. */
function editedInTiptap(draft: string, at: 'start' | 'end'): string {
  const opened = openDraft(schema, draft)
  const { tr } = EditorState.create({ doc: opened.doc })
  tr.insert(
    at === 'start' ? 0 : tr.doc.content.size,
    schema.node('paragraph', null, schema.text('typed')),
  )
  return draftText(tr.doc, opened)
}

/** The same for the Lexical composer: what it saves is what drafts are today. */
function throughLexical(draft: string): string {
  const editor = createEditor({
    namespace: 'test',
    nodes: [
      ...COMPOSER_MARKDOWN_NODES,
      FunctionMentionNode,
      FileMentionNode,
      SlashCommandNode,
    ],
    onError(error) {
      throw error
    },
  })
  editor.update(() => $fillComposerMarkdown(draft), { discrete: true })
  return editor.getEditorState().read(() => $exportComposerMarkdown())
}

const PIECES = [
  'plain words',
  '',
  '  two leading spaces and two trailing  ',
  'a *star*, a **pair**, ~~struck~~ and `code`',
  'snake_case, __init__.py, 2 * 3 * 4, **kwargs, x ~~ y, a\\*b',
  '^\\d+(\\.\\d+)*$ and C:\\Users\\me\\new',
  '- one',
  '- two with #file(src/a b.ts:3-9)',
  '  - nested @fn(engine::echo)',
  '1. first',
  '1. first\n   more\n2. second',
  '- one\n  - two\n    more of `two`\n    @fn(a::b) too',
  '**a****b** and ***c******d***',
  '2. second',
  '7. late start',
  '- [ ] open task',
  '- [x] done task',
  '# a heading',
  '#not a heading',
  '> quoted',
  '---',
  '```ts\nconst a = `x`\n\n  - not a list\n```',
  '```\n@fn(a::b) stays code\n```',
  '``two `ticks` ``',
  '/skill:coder/index do it',
  '@kanban(id="AB-12") and @session(id="c\\"1")',
  '<b>html</b> & [link](https://example.com/a_b_c)',
  'grüezi 雪 ❄️ 👩‍👩‍👧 مرحبا',
  '\ttabbed',
  '~~~\nnot a fence here',
  '```js title="x"\nnot a fence either',
  '```js title="x"\n- not a list\n```',
  '```js\nfoo()\n  ```',
  '   ```yaml\n   - b\n   ```',
  '#file( )',
  '#file(',
  'then (x) and #file(b.ts)',
  '- [X] ticked with a capital',
]

/** A repeatable shuffle, so a failure names a draft that fails again. */
function drafts(count: number): string[] {
  let seed = 20261224
  const next = (max: number) => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    return Math.floor((seed / 0x7fffffff) * max) % max
  }
  return Array.from({ length: count }, () =>
    Array.from({ length: 1 + next(6) }, () => PIECES[next(PIECES.length)]).join(
      '\n',
    ),
  )
}

/** Text after a code block nobody closed needs the closing line first. */
function missingFence(draft: string): string[] {
  const last = openDraft(schema, draft).doc.lastChild
  return last?.type.name === 'codeBlock' && !last.attrs.close
    ? [String(last.attrs.fence).trim()]
    : []
}

const withoutBlankLines = (text: string) =>
  text.split('\n').filter((line) => line.trim() !== '')

describe('a saved draft opened in the other composer', () => {
  it.each(PIECES)('comes back unchanged: %j', (piece) => {
    const saved = throughLexical(piece)
    expect(throughTiptap(saved)).toBe(saved)
  })

  it('comes back unchanged for mixes of them, there and back', () => {
    const changed = drafts(300).filter((draft) => {
      const saved = throughLexical(draft)
      const back = throughTiptap(saved)
      return back !== saved || throughLexical(back) !== saved
    })
    expect(changed).toEqual([])
  })

  // An unchanged draft is its own text, so only an edit shows what was read.
  // The classic composer repairs some drafts, so they also go in as written.
  it.each([
    ['start', 'saved by the classic composer', throughLexical],
    ['end', 'saved by the classic composer', throughLexical],
    ['start', 'as written', (draft: string) => draft],
    ['end', 'as written', (draft: string) => draft],
  ] as const)(
    'keeps every line when it is edited at the %s, %s; only blank lines may come, and a list line move under its item',
    (at, _, asSaved) => {
      const changed = [...PIECES, ...drafts(300)].flatMap((draft) => {
        const saved = asSaved(draft)
        const lines = withoutBlankLines(saved)
        const expected =
          at === 'start'
            ? ['typed', ...lines]
            : [...lines, ...missingFence(saved), 'typed']
        const after = withoutBlankLines(editedInTiptap(saved, at))
        const same = (lines: string[]) =>
          lines.map((line) => line.trimStart()).join('\n')
        return same(after) === same(expected) ? [] : [{ saved, after }]
      })
      expect({ count: changed.length, first: changed.slice(0, 4) }).toEqual({
        count: 0,
        first: [],
      })
    },
  )

  // Blank lines count here: one in a list would make it two.
  it.each([
    '1. first\n   more\n2. second',
    '- one\n  - two\n    more\n  - three',
    '- [ ] open\n  more\n- [x] done',
    '**a****b**\n*a****b*',
  ])('changes nothing in %j when a line is added below', (draft) => {
    const saved = throughLexical(draft)
    expect(saved).toBe(draft)
    const edited = editedInTiptap(saved, 'end')
    expect(edited.replace(/\n+typed$/, '')).toBe(draft)
    expect(throughLexical(edited)).toBe(edited)
  })

  it('keeps a code block with one blank line when something else changes', () => {
    expect(editedInTiptap('```\n\n```', 'end')).toBe('```\n\n```\ntyped')
  })

  it('saves empty lines that moved, though the text comes out the same', () => {
    const opened = openDraft(schema, 't\n---\nu\n\n---\nend')
    const { doc } = opened
    const blocks = doc.children.filter(
      ({ content }, i) => content.size > 0 || i !== 3,
    )
    const moved = doc.copy(
      Fragment.from([blocks[0], schema.node('paragraph'), ...blocks.slice(1)]),
    )
    expect(draftText(moved, opened)).not.toBe(opened.text)
  })

  it('saves an empty line added where one would be written anyway', () => {
    const opened = openDraft(schema, 'title\n---\nbody')
    const { tr } = EditorState.create({ doc: opened.doc })
    tr.insert(opened.doc.child(0).nodeSize, schema.node('paragraph'))
    expect(draftText(tr.doc, opened)).toBe('title\n\n---\nbody')
  })
})
