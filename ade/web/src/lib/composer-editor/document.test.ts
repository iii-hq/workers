// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Fragment, Node as ProseMirrorNode } from '@tiptap/pm/model'
import { EditorState } from '@tiptap/pm/state'
import { describe, expect, it } from 'vitest'
import {
  plainSchema,
  roundTrip,
  roundTripPlain,
  schema,
} from './editor-schema.fixture'
import { buildDocJson } from './from-markdown'
import { flatToMarkdown, flatToPm, markdownToFlat, pmToFlat } from './offsets'
import { serializeEditorDoc, serializeSelection } from './to-markdown'
import { tokenReplacements } from './token-replacements'
import { COMPOSER_TOKEN_NODE } from './tokens'

describe('literal editor answers', () => {
  const makeDoc = (value: string) =>
    ProseMirrorNode.fromJSON(
      plainSchema,
      buildDocJson(value, {
        literalText: true,
      }),
    )

  it.each(['  - [X] done\n\n**keep** /skill:my-skill #file(README.md)  \n'])(
    'preserves the complete answer through selection and serialization',
    (value) => {
      const doc = makeDoc(value)
      doc.check()
      const serialized = serializeEditorDoc(doc)
      expect(serialized.value).toBe(value)
      expect(serializeSelection(doc, 1, doc.content.size - 1)).toBe(value)
      for (let offset = 0; offset <= value.length; offset += 1) {
        expect(flatToMarkdown(serialized, offset)).toBe(offset)
      }
    },
  )
})

describe('composer rich text document model', () => {
  it('rebases reused marked runs and chips when editing preceding text', () => {
    const source =
      'First line\n> **review** /skill:check and *iterative* notes\n\nNext line'
    const docFrom = (value: string) =>
      ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    const doc = docFrom(source)
    serializeEditorDoc(doc)
    const editor = EditorState.create({ schema, doc })
    const changed = editor.apply(editor.tr.insertText('Extra ', 1)).doc
    expect(changed.child(1)).toBe(doc.child(1))
    expect(serializeEditorDoc(changed)).toEqual(
      serializeEditorDoc(docFrom('Extra ' + source)),
    )
  })

  // Prevents: a pasted diff that git refuses, as its lines were read as a list.
  it.each([
    '@@ -20,3 +20,3 @@\n function cn() {\n-  return a;\n+  return b;\n }',
    '@@ -1,5 +1,5 @@\n import a;\n\n function f() {\n-  return a;\n+  return b;\n }',
    '@@ -1,3 +1,3 @@\n  - one\n-  - two\n+  - @fn(a::b)\n   1. three',
  ])('keeps every line of a hunk as it is: %j', (value) => {
    expect(roundTrip(value).value).toBe(value)
  })

  it('reads a list again right behind a hunk', () => {
    const hunk = '@@ -1 +1 @@\n-  before\n+  after'
    expect(roundTrip(`${hunk}\n- item\nprose`).value).toBe(
      `${hunk}\n- item\n\nprose`,
    )
  })

  it.each([
    [
      'with room for it',
      '@@ -1,9 +1,9 @@\n fn\n\n- item\n- next',
      'bulletList',
    ],
    [
      'with no old lines',
      '@@ -0,0 +1,5 @@\n+foo\n\n- item\n- next',
      'bulletList',
    ],
    [
      'straddling the old range',
      '@@ -1,3 +1,5 @@\n fn\n\n- [ ] run\n- [ ] update',
      'taskList',
    ],
  ])('reads a list below a cut-off hunk %s', (_kind, value, type) => {
    const { content } = buildDocJson(value)
    expect(content.at(-1)).toMatchObject({ type, content: [{}, {}] })
  })

  it('rebuilds every chip when one sits inside italic or strikethrough', () => {
    for (const value of [
      'Plain @fn(a::b) ok, italic *@fn(a::b) is new*, strike @fn(a::b) end',
      'Plain @fn(a::b) ok, italic @fn(a::b) is new, strike ~~@fn(a::b)~~ end',
    ]) {
      const map = roundTrip(value)
      expect(map.value).toBe(value)
      expect(
        map.runs.filter((run) => run.nodeName === COMPOSER_TOKEN_NODE),
      ).toHaveLength(3)
    }
  })

  it.each([
    'plain text',
    'hello **bold** world',
    'a *italic* word and `code` here',
    'struck ~~out~~ now',
    '**a `code` c**',
    'line one\nline two',
    'trailing newline\n',
    '1. foo\n2. asdf\n',
    '- [x] done\n- [ ] next',
    '- [ ] parent\n  - [ ] child\n  - [ ] sibling\n- [ ] uncle',
    'para\n- [ ] task\n\npara',
    '#file(docs/My File.md:3-9) and /skill:my-skill please',
    '@fn(engine::echo) for @kanban(id="AB-12"), then **@fn(a::b)**',
    'snake_case stays literal',
    '**bold** then #file(README.md) then *italic*',
  ])('round-trips %s through a real ProseMirror document', (value) => {
    expect(roundTrip(value).value).toBe(value)
  })

  it.each([
    'text\n\n',
    'para\n- [ ] task\npara',
    '**before #file(README.md) after**',
  ])('maps editable positions in %s', (value) => {
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    const map = serializeEditorDoc(doc)
    for (let flat = 0; flat <= map.docLength; flat += 1) {
      const position = flatToPm(map, flat)
      expect(doc.resolve(position).parent.isTextblock).toBe(true)
      expect(pmToFlat(map, position)).toBe(flat)
      expect(markdownToFlat(map, flatToMarkdown(map, flat))).toBe(flat)
    }
  })

  it.each([
    { parts: [{ text: 'hello ', marks: ['bold'] }], expected: '**hello** ' },
    { parts: [{ text: ' hello ', marks: ['code'] }], expected: '` hello `' },
  ])(
    'keeps boundary whitespace outside emphasis in $expected',
    ({ parts, expected }) => {
      const doc = schema.node('doc', null, [
        schema.node(
          'paragraph',
          null,
          parts.map(({ text, marks }) =>
            schema.text(
              text,
              marks.map((name) => schema.mark(name)),
            ),
          ),
        ),
      ])
      const map = serializeEditorDoc(doc)
      expect(map.value).toBe(expected)
      const rebuilt = ProseMirrorNode.fromJSON(schema, buildDocJson(map.value))
      expect(rebuilt.textContent).toBe(doc.textContent)
      expect(serializeEditorDoc(rebuilt).value).toBe(map.value)
      for (let flat = 0; flat <= map.docLength; flat += 1) {
        expect(pmToFlat(map, flatToPm(map, flat))).toBe(flat)
        expect(markdownToFlat(map, flatToMarkdown(map, flat))).toBe(flat)
        if (flat < map.docLength && !/\s/.test(doc.textContent[flat]!)) {
          expect(
            rebuilt
              .resolve(flat + 1)
              .nodeAfter!.marks.map((mark) => mark.type.name),
          ).toEqual(
            doc
              .resolve(flat + 1)
              .nodeAfter!.marks.map((mark) => mark.type.name),
          )
        }
      }
    },
  )

  it.each([
    'hello **bold** stays literal',
    '- [ ] stays a paragraph',
    '**bold** then #file(README.md) then *italic*',
  ])('round-trips %s byte-identically in plain mode', (value) => {
    expect(roundTripPlain(value).value).toBe(value)
  })

  it.each([
    '- one\n- two',
    '* star\n* star two',
    '1. first\n2. second',
    '3. starts at three\n4. four',
    '- parent\n  - child\n  - sibling\n- uncle',
    '1. ordered\n   - bullet child\n2. next',
    '- [ ] task\n- bullet after',
    'para\n- item\n\npara',
    'para\n\n\n2. after an extra blank',
    '- item\n\n- after a blank',
    '- item one\n```ts\ncode\n```\n- item two',
  ])('round-trips the list %s through a real ProseMirror document', (value) => {
    expect(roundTrip(value).value).toBe(value)
  })

  it('keeps a ten-digit number at line start as a paragraph, not an ordered list', () => {
    const json = buildDocJson('1234567890. call me')
    expect(json.content?.[0]?.type).toBe('paragraph')
  })

  it.each([
    '> line one\n> line two',
    '> **bold** and #file(README.md) inside',
    'before\n> quoted',
    '> quoted\n\ncomment',
  ])(
    'round-trips the quote %s through a real ProseMirror document',
    (value) => {
      expect(roundTrip(value).value).toBe(value)
    },
  )

  describe('a paragraph after a quote', () => {
    const paragraph = (text?: string) => ({
      type: 'paragraph',
      ...(text ? { content: [{ type: 'text', text }] } : {}),
    })
    const quote = (...lines: string[]) => ({
      type: 'blockquote',
      attrs: { prefix: '> ' },
      content: lines.map((line) => paragraph(line)),
    })
    const serialize = (...content: object[]) => {
      const doc = ProseMirrorNode.fromJSON(schema, { type: 'doc', content })
      doc.check()
      return { doc, map: serializeEditorDoc(doc) }
    }

    it('is written after a blank line, or Markdown folds it into the quote', () => {
      expect(
        serialize(quote('quoted'), paragraph('Comment to it')).map.value,
      ).toBe('> quoted\n\nComment to it')
      expect(serialize(quote('a', 'b'), paragraph('comment')).map.value).toBe(
        '> a\n> b\n\ncomment',
      )
    })

    it('keeps every offset mapped through the blank line', () => {
      const { doc, map } = serialize(quote('quoted'), paragraph('Comment'))
      for (let flat = 0; flat <= map.docLength; flat += 1) {
        expect(markdownToFlat(map, flatToMarkdown(map, flat))).toBe(flat)
      }
      // The caret on the end of the quote stays on it, and the blank line is
      // not a place to type: it clamps to the start of the comment.
      expect(flatToMarkdown(map, 'quoted'.length)).toBe('> quoted'.length)
      expect(markdownToFlat(map, '> quoted\n'.length)).toBe('quoted'.length + 1)
      expect(flatToMarkdown(map, 'quoted'.length + 1)).toBe(
        '> quoted\n\n'.length,
      )
      expect(flatToPm(map, 'quoted'.length + 1)).toBe(doc.child(0).nodeSize + 1)
    })
  })

  describe('a paragraph after a list', () => {
    it.each([
      ['a numbered list', '1. a\n2. b\n3. c', 0],
      ['a task list', '- [ ] a', 0],
    ])(
      'is written after a blank line after %s, or Markdown folds it into the last item',
      (_kind, list, emptyLines) => {
        const listJson = buildDocJson(list)
        const doc = ProseMirrorNode.fromJSON(schema, {
          type: 'doc',
          content: [
            ...listJson.content,
            ...Array.from({ length: emptyLines }, () => ({
              type: 'paragraph',
            })),
            { type: 'paragraph', content: [{ type: 'text', text: 'd' }] },
          ],
        })
        doc.check()
        expect(doc.childCount).toBe(2 + emptyLines)
        const { value } = serializeEditorDoc(doc)
        expect(value).toBe(`${list}\n\n${'\n'.repeat(emptyLines)}d`)
        const reopened = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
        expect(reopened.toJSON()).toEqual(doc.toJSON())
      },
    )
  })

  it.each(['---', 'text\n***\nmore'])(
    'round-trips the rule %s through a real ProseMirror document',
    (value) => {
      expect(roundTrip(value).value).toBe(value)
    },
  )

  it.each([
    '# Heading',
    '#1234 is a pull request, not a heading',
    'text\n# Heading\ntext',
    '# Heading\n- item\n> quote\n---',
  ])(
    'round-trips the heading %s through a real ProseMirror document',
    (value) => {
      expect(roundTrip(value).value).toBe(value)
    },
  )

  it.each([
    '```ts\nconst a = 1;\n```',
    'before\n```ts\nconst a = 1;\n```\nafter',
    '```ts\n  indented\n    deeper\n```',
    '~~~py\ncode\n~~~',
    '````\n```\n````',
    '```ts\ncode without a closing fence',
    '```ts\n**not bold** and #file(README.md) stay literal\n```',
    '```ts title="a.ts"\nconst a = 1\n```\nafter',
    '```js\nfoo()\n  ```\nafter',
    '1. step\n   ```yaml\n   - b\n   ```\n2. next',
  ])('round-trips the fenced block %s', (value) => {
    expect(roundTrip(value).value).toBe(value)
  })

  const blockTypes = (value: string) =>
    buildDocJson(value).content.map((node) => node.type)

  it.each([
    [
      'more than a language',
      '```ts title="a.ts"\n# not a heading\n```\n@fn(a::b)',
    ],
    [
      'shorter fences in it',
      '````md title="README.md"\n```js\nfoo()\n```\n````\nafter',
    ],
    ['an indented closing line', '```js\nfoo()\n  ```\nafter'],
    ['an indented opening line', '  ```js\n- @fn(a::b)\n  ```\nafter'],
  ])('reads a fence with %s as code, and what follows as prose', (_, value) => {
    expect(blockTypes(value)).toEqual(['codeBlock', 'paragraph'])
  })

  it.each([
    ['``` is how code starts\n- one', ['paragraph', 'bulletList']],
    ['``` is how\n\n```\nfoo()\n```', ['paragraph', 'paragraph', 'codeBlock']],
    ['```ts title="a.ts"\n```js\nfoo()\n```', ['paragraph', 'codeBlock']],
    ['~~~\n- one\n~~~', ['paragraph', 'bulletList', 'paragraph']],
  ])('reads %j as prose where no fence is closed', (value, types) => {
    expect(blockTypes(value)).toEqual(types)
  })

  it.each([
    ['```ts title="a.ts"\nx\n```\nafter', '```js'],
    ['```ts title="a.ts"\nx\n```\nafter', 'a\n```\nb\n```'],
    ['```\nx\n```\nafter', '```js\nb\n```'],
    ['```\n\n```\nafter', 'a'],
  ])('reads %j back as it is once its code is %j', (value, code) => {
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    const edited = doc.copy(
      doc.content.replaceChild(
        0,
        doc.child(0).copy(Fragment.from(schema.text(code))),
      ),
    )
    const stored = serializeEditorDoc(edited).value
    const again = ProseMirrorNode.fromJSON(schema, buildDocJson(stored))
    expect(again.children.map((block) => block.textContent)).toEqual([
      code,
      'after',
    ])
  })

  it('keeps the indentation of a fence it makes longer', () => {
    const doc = ProseMirrorNode.fromJSON(
      schema,
      buildDocJson('  ```\na\n  ```'),
    )
    const code = doc.firstChild!
    const longer = code.copy(Fragment.from(schema.text('a\n```')))
    expect(serializeEditorDoc(doc.copy(Fragment.from(longer))).value).toBe(
      '  ````\na\n```\n  ````',
    )
  })

  it('keeps an indented line in the list item it follows', () => {
    const doc = ProseMirrorNode.fromJSON(
      schema,
      buildDocJson(
        '9. nine\n  more **bold**\n10. ten\n\tand @fn(a::b)\n\n  prose',
      ),
    )
    doc.check()
    expect(doc.children.map((block) => block.type.name)).toEqual([
      'orderedList',
      'paragraph',
    ])
    expect(doc.firstChild!.childCount).toBe(2)
    // It is saved under the item's text.
    expect(serializeEditorDoc(doc).value).toBe(
      '9. nine\n   more **bold**\n10. ten\n    and @fn(a::b)\n\n  prose',
    )
  })

  it.each([
    ['1. first\n   mid\n   more\n2. second', '1. first\n   more\n2. second'],
    ['- [ ] first\n  mid\n- [ ] second', '- [ ] first\n- [ ] second'],
  ])('keeps the list whole when a line in %j is emptied', (value, saved) => {
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    let at = 0
    doc.descendants((node, pos) => {
      if (node.text === 'mid') at = pos
    })
    const { tr } = EditorState.create({ doc })
    expect(serializeEditorDoc(tr.delete(at, at + 3).doc).value).toBe(saved)
  })

  it.each(['**`c`**`c`', '`c`**`c`**', '*`a`***`b`**~~`c`~~', '**a `b`** `c`'])(
    'keeps the marks around code in %j',
    (value) => expect(roundTrip(value).value).toBe(value),
  )

  it('keeps a fence-like line far inside the code', () => {
    expect(blockTypes('```\na: |\n    ```\n```')).toEqual(['codeBlock'])
  })

  it('builds math fences as code blocks', () => {
    const value = 'before\n```math\nx + y\n```\n\n```math\na + b\n```'
    const content = buildDocJson(value).content
    expect(
      content
        .filter((node) => node.type === 'codeBlock')
        .map((node) => node.content),
    ).toEqual([
      [{ type: 'text', text: 'x + y' }],
      [{ type: 'text', text: 'a + b' }],
    ])
    expect(roundTrip(value).value).toBe(value)
  })

  it('writes code holding a closing fence inside a longer fence', () => {
    const doc = ProseMirrorNode.fromJSON(schema, {
      type: 'doc',
      content: [
        {
          type: 'codeBlock',
          attrs: { fence: '```', close: '\n```' },
          content: [{ type: 'text', text: 'initial\n```\nsecret' }],
        },
      ],
    })
    const stored = serializeEditorDoc(doc).value
    expect(stored).toBe('````\ninitial\n```\nsecret\n````')
    expect(buildDocJson(stored).content).toHaveLength(1)
    expect(roundTrip(stored).value).toBe(stored)
  })

  it("keeps a chip's source in a fence as literal text", () => {
    const value =
      '```\nsee #file(b.md) and /skill:babysit now @fn(a::b) ok\n```\nafter'
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    const map = serializeEditorDoc(doc)
    expect(map.value).toBe(value)
    expect(map.runs.filter((run) => run.kind === 'token')).toEqual([])
    for (let flat = 0; flat <= map.docLength; flat += 1) {
      expect(markdownToFlat(map, flatToMarkdown(map, flat))).toBe(flat)
    }
    expect(tokenReplacements(doc)).toEqual([])
  })
})

describe('serializeSelection', () => {
  function copy(value: string, first: string, last: string) {
    const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
    let from = -1
    let to = -1
    doc.descendants((node, pos) => {
      if (!node.isText) return true
      const text = node.text ?? ''
      if (from < 0 && text.includes(first)) from = pos + text.indexOf(first)
      if (text.includes(last)) to = pos + text.lastIndexOf(last) + last.length
      return false
    })
    return serializeSelection(doc, from, to)
  }

  it('keeps the markers of the list items it spans', () => {
    expect(copy('- one\n- two\n- three', 'one', 'two')).toBe('- one\n- two')
    expect(copy('3) one\n4) two', 'one', 'two')).toBe('3) one\n4) two')
    expect(copy('- [ ] one\n- [x] two', 'one', 'two')).toBe(
      '- [ ] one\n- [x] two',
    )
  })

  // Prevents: a copied line with a stray `- ` or an empty code block behind it.
  it.each([
    ['- one\n- two', '- one\n'],
    ['- one\n- more\n- two', '- one\n- more\n'],
    ['- one\n---\n- two', '- one\n---\n'],
    ['> one\n> two', '> one\n'],
    ['one\n## two', 'one\n'],
    ['one\n```\ntwo\n```', 'one\n'],
    ['one\ntwo', 'one\n'],
  ])(
    'leaves the next block out when nothing of it is selected: %j',
    (value, copied) => {
      const doc = ProseMirrorNode.fromJSON(schema, buildDocJson(value))
      const at = (words: string) => {
        let found = -1
        doc.descendants((node, pos) => {
          if (node.isText && node.text!.includes(words))
            found = pos + node.text!.indexOf(words)
        })
        return found
      }
      expect(serializeSelection(doc, at('one'), at('two'))).toBe(copied)
    },
  )

  it.each([
    [
      '- one\n  - two\n    - three\n  - four\n- five',
      'three',
      '    - three\n  - four\n- five',
    ],
    ['- [x] one\n  - [ ] two\n- [ ] five', 'two', '  - [ ] two\n- [ ] five'],
  ])(
    'omits the marker of a parent item whose text is not selected: %j',
    (value, first, copied) => {
      expect(copy(value, first, 'five')).toBe(copied)
    },
  )
})
