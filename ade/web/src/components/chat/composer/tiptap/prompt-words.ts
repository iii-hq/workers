import { type Editor, Extension } from '@tiptap/core'
import { closeHistory } from '@tiptap/pm/history'
import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import { type EditorState, Plugin, PluginKey } from '@tiptap/pm/state'
import { Decoration, DecorationSet } from '@tiptap/pm/view'
import { useLayoutEffect, useMemo } from 'react'
import { COMPOSER_TOKEN_NODE } from '@/lib/composer-editor/tokens'
import {
  type DraftPrompt,
  keepPrompt,
  type PromptState,
  prefixIn,
  promptPrefix,
  readPrompt,
} from '@/lib/prompt-words'
import { ATOM, codeIn, type Line, linesOf } from './draft-lines'
import { COMPOSER_ATTACHMENT_NODE } from './nodes'
import { useEditorState } from './use-editor-state'

/**
 * Lights up the words that set the model's effort (`lib/prompt-words`). A
 * decoration only: the draft changes by the picker's row alone.
 */

interface WordState {
  prompt: PromptState
  decorations: DecorationSet
}

const Key = new PluginKey<WordState>('composer-prompt-words')
const { state: NOTHING } = readPrompt('', [])

/**
 * A line as `readPrompt` takes it, each place in it where it was: code is no
 * text, a file's chip is a blank, and a skill's is the `/command` it stands for.
 */
function plainText(line: Line): string {
  if (line.silent) return ATOM.repeat(line.text.length)
  let { text } = line
  const put = (at: number, by: string) => {
    text = text.slice(0, at) + by + text.slice(at + by.length)
  }
  for (const { start, end } of codeIn(line))
    put(start, ATOM.repeat(end - start))
  line.node.forEach(({ type, attrs }, at) => {
    if (type.name === COMPOSER_ATTACHMENT_NODE) put(at, ' ')
    if (type.name === COMPOSER_TOKEN_NODE && attrs.kind === 'skill')
      put(at, '/')
  })
  return text
}

const isParagraph = (node: ProseMirrorNode | null) =>
  node?.type.name === 'paragraph'

function read(
  doc: ProseMirrorNode,
  words: readonly string[],
  before: PromptState,
): WordState {
  if (words.length === 0)
    return { prompt: NOTHING, decorations: DecorationSet.empty }
  const { lines } = linesOf(doc)
  const { state, places } = readPrompt(
    lines.map(plainText).join('\n'),
    words,
    isParagraph(doc.firstChild),
  )
  let at = 0
  const lit = places.map(({ start, end }) => {
    while (at + 1 < lines.length && lines[at + 1].start <= start) at += 1
    const shift = lines[at].pos - lines[at].start
    return Decoration.inline(start + shift, end + shift, {
      class: 'composer-prompt-word',
    })
  })
  return {
    prompt: keepPrompt(before, state),
    decorations: DecorationSet.create(doc, lit),
  }
}

export const ComposerPromptWords = Extension.create({
  name: 'composer-prompt-words',
  addProseMirrorPlugins() {
    // Outside the state, which starts anew with every draft that is opened.
    let words: readonly string[] = []
    return [
      new Plugin<WordState>({
        key: Key,
        state: {
          init: (_, { doc }) => read(doc, words, NOTHING),
          apply: (tr, old, _, { doc }) => {
            const told = tr.getMeta(Key) as readonly string[] | undefined
            if (told) words = told
            return told || tr.docChanged ? read(doc, words, old.prompt) : old
          },
        },
        props: { decorations: (state) => Key.getState(state)?.decorations },
      }),
    ]
  },
})

/** Writes the word in front of the draft, or takes it away: one undo step, and
 *  the caret stays in the person's words. */
function setPrefix(
  editor: Editor,
  word: string | null,
  words: readonly string[],
): void {
  const { state, schema } = editor
  const tr = closeHistory(state.tr)
  const [first] = linesOf(state.doc).lines
  const old =
    isParagraph(state.doc.firstChild) && prefixIn(plainText(first), words)
  if (old) {
    // A file's chip is a blank there, and no part of the prefix.
    const chip = first.text.indexOf(ATOM, old.start)
    const end = chip < 0 ? old.end : Math.min(old.end, chip)
    tr.delete(first.pos + old.start, first.pos + end)
    for (
      let line = tr.doc.firstChild;
      isParagraph(line) && line?.content.size === 0 && tr.doc.childCount > 1;
      line = tr.doc.firstChild
    )
      tr.delete(0, line.nodeSize)
  }
  if (word) {
    const line = schema.text(promptPrefix(word))
    tr.insert(0, schema.nodes.paragraph.create(null, line))
  }
  if (tr.docChanged) editor.view.dispatch(tr)
}

const promptOf = (state: EditorState) => Key.getState(state)?.prompt ?? NOTHING

/** What the model's words do in this editor's draft. */
export function usePromptWords(
  editor: Editor | null,
  words: readonly string[] | undefined,
): DraftPrompt {
  useLayoutEffect(() => {
    if (!editor || editor.isDestroyed) return
    const { tr } = editor.state
    editor.view.dispatch(
      tr.setMeta(Key, words ?? []).setMeta('addToHistory', false),
    )
  }, [editor, words])
  const prompt = useEditorState(editor, promptOf, NOTHING)
  return useMemo(
    () => ({
      ...prompt,
      setPrefix: (word) => {
        if (editor && !editor.isDestroyed) setPrefix(editor, word, words ?? [])
      },
    }),
    [editor, prompt, words],
  )
}
