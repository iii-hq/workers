// @vitest-environment jsdom

import { $isCodeNode } from '@lexical/code-core'
import { $isListItemNode, $isListNode } from '@lexical/list'
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isParagraphNode,
  createEditor,
  type LexicalEditor,
} from 'lexical'
import { describe, expect, it, vi } from 'vitest'
import {
  $composerNodesFromMarkdown,
  $exportComposerMarkdown,
  $fillComposerMarkdown,
  COMPOSER_MARKDOWN_NODES,
  looksLikeComposerMarkdown,
} from './composer-markdown'
import { diffLines } from './diff-lines'
import { FileMentionNode } from './FileMentionNode'
import { FunctionMentionNode } from './FunctionMentionNode'
import { $createSlashCommandNode, SlashCommandNode } from './SlashCommandNode'

function headless(): LexicalEditor {
  return createEditor({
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
}

/** Read `text` in and write it back out. */
function roundTrip(text: string): string {
  const editor = headless()
  editor.update(() => $fillComposerMarkdown(text), { discrete: true })
  return editor.getEditorState().read(() => $exportComposerMarkdown())
}

describe('composer markdown round trip', () => {
  it.each([
    ['prose', 'hello world'],
    ['blank lines between paragraphs', 'one\n\ntwo\n\n\nthree'],
    ['a bullet list', '- a\n- b\n- c'],
    ['a numbered list', '1. a\n2. b\n3. c'],
    ['a numbered list starting late', '4. d\n5. e'],
    ['a nested bullet list', '- a\n  - b\n    - c\n- d'],
    ['a nested list under a number', '1. a\n   - b\n   - c\n2. d'],
    ['a soft break inside an item', '- a\n  continued\n- b'],
    ['a list then prose', '- a\n- b\n\nthen prose'],
    ['prose then a list', 'intro\n- a\n- b'],
    ['a bullet list then a numbered one', '- a\n1. b'],
    ['a fenced block', '```\nlet a = 1\nlet b = 2\n```'],
    ['a fenced block with a language', '```ts\nconst x: number = 1\n```'],
    ['a fenced block with blank lines', '```\na\n\nb\n```'],
    ['an empty fenced block', '```js\n```'],
    ['a fence containing backticks', '````\n```\ninner\n```\n````'],
    ['inline code', 'run `npm test` now'],
    ['inline code with a backtick', 'the ``a`b`` span'],
    ['inline code starting with a backtick', 'the `` `a` `` span'],
    ['inline code inside an item', '- run `make`\n- done'],
    [
      'everything',
      'Fix this:\n- step `one`\n- step two\n  - detail\n\n```sh\nnpm test\n```\nthanks',
    ],
  ])('%s', (_, text) => {
    expect(roundTrip(text)).toBe(text)
  })

  it('never escapes or unescapes prose punctuation', () => {
    const text = 'match /\\.(ts|tsx)$/ and snake_case *not bold* \\( \\* &#32;'
    expect(roundTrip(text)).toBe(text)
  })

  // Prevents: `/skill:reviewplease`, while the box shows the skill.
  it.each<[string, string, string]>([
    ['', 'please now', '/skill:review please now'],
    ['see', '', 'see /skill:review'],
    ['(', ')', '(/skill:review)'],
    ['', '. Then', '/skill:review. Then'],
    ['', '.x', '/skill:review .x'],
    ['', '-x', '/skill:review -x'],
    ['', ', and', '/skill:review, and'],
    ['`x`', ' ok', '`x` /skill:review ok'],
    ['(a)', '', '(a) /skill:review'],
    ['"', '"', '" /skill:review"'],
    ['😀', '', '😀 /skill:review'],
    ['**', ' it**', '**/skill:review it**'],
    ['**', ' it', '** /skill:review it'],
    ['**', ' it ** x', '** /skill:review it ** x'],
    ['~', '', '~ /skill:review'],
    ['**fix**', '', '**fix** /skill:review'],
    ['हिन्दी', '', 'हिन्दी /skill:review'],
  ])(
    'writes a space beside a skill between %j and %j',
    (before, after, text) => {
      const editor = headless()
      const exported = () =>
        editor.getEditorState().read(() => $exportComposerMarkdown())
      editor.update(
        () => {
          const line = $createParagraphNode()
          if (before) line.append($createTextNode(before))
          line.append($createSlashCommandNode('/skill:review'))
          if (after) line.append($createTextNode(after))
          $getRoot().clear().append(line)
        },
        { discrete: true },
      )
      expect(exported()).toBe(text)
    },
  )

  it('leaves another command and the words beside it alone', () => {
    const editor = headless()
    editor.update(
      () =>
        $getRoot()
          .clear()
          .append(
            $createParagraphNode().append(
              $createSlashCommandNode('/compact'),
              $createTextNode('x'),
            ),
          ),
      { discrete: true },
    )
    expect(editor.getEditorState().read(() => $exportComposerMarkdown())).toBe(
      '/compactx',
    )
  })

  it('keeps a `/skill:` pill and mention tokens as their text', () => {
    const text =
      '- use /skill:review here\n- see @fn(a::b) and #file(src/x.ts:1-2)'
    expect(roundTrip(text)).toBe(text)
  })

  // Prevents: an added line of a diff that reaches the agent as a removed one.
  it.each([
    [
      'a diff',
      'diff --git a/run.sh b/run.sh\n--- a/run.sh\n+++ b/run.sh\n@@ -1,4 +1,5 @@\n set -e\n-  old step\n+  new step\n+  one more\n   indented context\n done\nWhy?',
    ],
    ['one that only removes', '@@ -1,3 +1,2 @@ fn a\n x\n-  gone\n     deep'],
    ['two hunks', '@@ -1 +1 @@\n- a\n+ b\n@@ -9 +9 @@\n- c\n+ d\n\n- a list'],
    [
      'an empty context line without its space',
      '@@ -1,20 +1,20 @@\n-  a\n+  b\n\n-  c\n     deep\n   e',
    ],
    ['a merge', '@@@ -1,2 -1,2 +1,2 @@@\n    - one\n- two\n -three'],
    [
      'a fence in a hunk',
      '@@ -1,9 +1,9 @@\n ```sh\n- ls ``a``\n+ ls -l\n\n c\n ```\nWhy?',
    ],
    ['one added line', '+ const a = 1'],
    [
      'a piece without its header',
      '   const a = 1\n-  const b = 2\n   return a\n }\n+function c() {\n+  return 3\n+}\nIs this right?',
    ],
    [
      'a piece with a header and a fence in it',
      '+- run it\n ```\n- a\n   b\n@@ -9,2 +8,2 @@\n-  c\n   d',
    ],
    [
      'a piece with one fence of a block, and a block below it',
      '+ a\n ```\n b\nWhy?\n```\ncode\n```',
    ],
    [
      'a piece with an empty context line above its one fence',
      '+ a\n \n ```js\n b\nWhy?\n```\ncode\n```',
    ],
    [
      'a piece with a header in its block',
      '+ a\n ```\n b\n@@ -5,3 +5,4 @@\n+ c\n ```\nWhy?',
    ],
    ['a piece that only removes', ' if (a) {\n-  gone()\n-}\n     deep'],
    ['a list with a `+` in it', '1. a\n   + b\n2. c\n* d'],
    ['a sum', '5\n+ 3\n= 8'],
  ])('keeps %s as it was pasted', (_, text) => {
    expect(roundTrip(text)).toBe(text)
  })

  // Prevents: a paste that is all fences, and the box stands still for seconds.
  it.each([
    ['open', []],
    ['closed at the end', ['```']],
  ])('looks through many fences once, %s', (_, end) => {
    const test = vi.spyOn(RegExp.prototype, 'test')
    const lines = ['+ a', ...Array(2_000).fill(' ```js'), ...end]
    diffLines(lines)
    const looks = test.mock.calls.length
    test.mockRestore()
    expect(looks).toBeLessThan(lines.length * 10)
  })

  it('reads a diff in a fence as code, and the text around it as before', () => {
    const editor = headless()
    const read = (text: string) => {
      editor.update(() => $fillComposerMarkdown(text), { discrete: true })
      return editor.getEditorState().read(() =>
        $getRoot()
          .getChildren()
          .map((node) => [node.getType(), node.getTextContent()]),
      )
    }
    const fenced = ['code', '- old\n+ new\n\nmore']
    const kinds = read(
      '- a\n- b\n```diff\n- old\n+ new\n\nmore\n```\n- c\nThen test.',
    )
    expect(kinds.map(([kind]) => kind)).toEqual([
      'list',
      'code',
      'list',
      'paragraph',
    ])
    expect(kinds[1]).toEqual(fenced)
    // Prevents: a closing fence read as an opening one, with the rest in it.
    const indented = read(
      '1. Apply:\n\n   ```diff\n- old\n+ new\n\nmore\n   ```\n\n2. Test',
    )
    expect(indented).toContainEqual(fenced)
    expect(indented.at(-1)?.[0]).toBe('list')
    // All of it could stand in a diff, and the sentence below it is none.
    const listed = read('+ a\n\n ```yaml\n- name: x\n```\nAfter')
    expect(listed).toContainEqual(['code', '- name: x'])
    expect(listed.at(-1)).toEqual(['paragraph', 'After'])
    for (const close of [' ```', '```']) {
      const below = read(`+ a\n\n \`\`\`js\nconst x = 1\n${close}\nAfter`)
      expect(below).toContainEqual(['code', 'const x = 1'])
      expect(below.at(-1)).toEqual(['paragraph', 'After'])
    }
  })

  it('leaves an unbalanced backtick alone', () => {
    expect(roundTrip('a ` b')).toBe('a ` b')
    expect(roundTrip('a `` b')).toBe('a `` b')
  })
})

describe('composer markdown structure', () => {
  it('builds lists, code blocks and paragraphs', () => {
    const editor = headless()
    editor.update(
      () => $fillComposerMarkdown('intro\n- a\n  - b\n```py\nprint(1)\n```'),
      { discrete: true },
    )
    editor.getEditorState().read(() => {
      const [p, list, code] = $getRoot().getChildren()
      expect($isParagraphNode(p)).toBe(true)
      expect($isListNode(list)).toBe(true)
      if (!$isListNode(list)) throw new Error('unreachable')
      const [a, wrapper] = list.getChildren()
      expect($isListItemNode(a) && a.getTextContent()).toBe('a')
      expect(
        $isListItemNode(wrapper) && $isListNode(wrapper.getFirstChild()),
      ).toBe(true)
      expect($isCodeNode(code)).toBe(true)
      if (!$isCodeNode(code)) throw new Error('unreachable')
      expect(code.getLanguage()).toBe('py')
      expect(code.getTextContent()).toBe('print(1)')
    })
  })

  it('marks inline code as the code text format', () => {
    const editor = headless()
    editor.update(() => $fillComposerMarkdown('run `x` now'), {
      discrete: true,
    })
    editor.getEditorState().read(() => {
      const texts = $getRoot().getAllTextNodes()
      expect(
        texts.map((t) => [t.getTextContent(), t.hasFormat('code')]),
      ).toEqual([
        ['run ', false],
        ['x', true],
        [' now', false],
      ])
    })
  })

  it('always yields at least one paragraph', () => {
    const editor = headless()
    editor.update(
      () => {
        expect($composerNodesFromMarkdown('')).toHaveLength(1)
      },
      { discrete: true },
    )
  })

  it('exports a code-formatted run as one span and closes an unterminated fence', () => {
    const editor = headless()
    editor.update(
      () => {
        const p = $createParagraphNode()
        p.append(
          $createTextNode('a'),
          $createTextNode('b').setFormat('code'),
          $createTextNode('c').setFormat('code'),
        )
        $getRoot().append(p)
      },
      { discrete: true },
    )
    expect(editor.getEditorState().read(() => $exportComposerMarkdown())).toBe(
      'a`bc`',
    )
    expect(roundTrip('```\nopen')).toBe('```\nopen\n```')
  })
})

describe('looksLikeComposerMarkdown', () => {
  it('spots line breaks, backticks and list lines', () => {
    expect(looksLikeComposerMarkdown('plain words')).toBe(false)
    expect(looksLikeComposerMarkdown('two\nlines')).toBe(true)
    expect(looksLikeComposerMarkdown('run `x`')).toBe(true)
    expect(looksLikeComposerMarkdown('- item')).toBe(true)
    expect(looksLikeComposerMarkdown('1. item')).toBe(true)
  })
})
