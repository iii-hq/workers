import { $isListItemNode } from '@lexical/list'
import {
  $createParagraphNode,
  $createRangeSelection,
  $getRoot,
  $getSelection,
  $isRangeSelection,
  $isTextNode,
  $setSelection,
  createEditor,
  type EditorState,
  HISTORIC_TAG,
  HISTORY_PUSH_TAG,
  type LexicalEditor,
  SKIP_DOM_SELECTION_TAG,
} from 'lexical'
import {
  type EditorPlace,
  type EditorWords,
  markFor,
  type SavedPlace,
  typesOutside,
} from '@/lib/composer-place'
import { $isAttachmentNode } from './AttachmentNode'
import {
  $exportComposerMarkdown,
  $fillComposerMarkdown,
} from './composer-markdown'
import {
  $flat,
  $offsetOf,
  $pointAt,
  $select,
  $selectedLetters,
  $selectionOnPage,
  amongFiles,
  changeOf,
  type Flat,
  follow,
  followWords,
  isCodeAt,
  lastOf,
  type Range,
} from './letters'

/** An editor nobody sees, with the same kinds of nodes. */
function copyOf(editor: LexicalEditor): LexicalEditor {
  return createEditor({
    namespace: 'iii-chat-place',
    nodes: [...editor._nodes.values()].map(({ klass }) => klass),
    onError: (error) => {
      throw error
    },
  })
}

/** What is written on either side of `offset` once something stands there. */
function writtenAround(
  editor: LexicalEditor,
  offset: number,
  format?: number,
): { before: string; after: string } {
  // Cleared, and nothing loaded yet: a copy must not be that empty.
  if (editor.getEditorState().read(() => $getRoot().isEmpty())) {
    return { before: '', after: '' }
  }
  const mark = markFor(editor.getEditorState().read(() => $flat().text))
  const copy = copyOf(editor)
  copy.setEditorState(
    copy.parseEditorState(JSON.stringify(editor.getEditorState().toJSON())),
  )
  copy.update(
    () => void $select($flat(), offset, offset, format).insertText(mark),
    { discrete: true },
  )
  const [before, after = ''] = copy
    .getEditorState()
    .read(() => $exportComposerMarkdown())
    .split(mark)
  return { before, after }
}

/** And the way back, for the editor that opened that text. */
function readBack(
  editor: LexicalEditor,
  flat: Flat,
  { before, after }: { before: string; after: string },
  behind: ReadonlySet<string>,
): { at: number; format: number } | null {
  const mark = markFor(before + after)
  const copy = copyOf(editor)
  copy.update(() => $fillComposerMarkdown(before + mark + after), {
    discrete: true,
  })
  const found = copy.getEditorState().read(() => {
    const { text, leaves } = $flat()
    const at = text.indexOf(mark)
    const leaf = leaves.find(
      ({ start, length }) => start <= at && at < start + length,
    )
    const format = $isTextNode(leaf?.node) ? leaf.node.getFormat() : 0
    return at < 0 ? null : { at, format }
  })
  if (!found) return null
  let { at } = found
  // The saved text has no letter for a chip.
  for (const { node, start } of flat.leaves) {
    if (!$isAttachmentNode(node)) continue
    if (start < at || (start === at && !behind.has(node.getId()))) at += 1
  }
  return at <= flat.text.length ? { at, format: found.format } : null
}

/**
 * Writes spoken words over a stretch and answers where they end. `follows`:
 * whether the caret, from its first letter to its last, goes behind them.
 */
type Write = (
  words: string,
  at: Range,
  follows: (first: number, last: number, length: number) => boolean,
) => number

function writer(editor: LexicalEditor, format?: number): Write {
  return (words, at, follows) => {
    const elsewhere = typesOutside(editor.getRootElement())
    let end = at.from
    const before = editor.getEditorState()
    editor.update(
      () => {
        const root = $getRoot()
        if (root.isEmpty()) root.append($createParagraphNode())
        const flat = $flat()
        const selection = $selectionOnPage(editor)
        const caret = $isRangeSelection(selection)
          ? {
              anchor: $offsetOf(flat, selection.anchor),
              focus: $offsetOf(flat, selection.focus),
            }
          : null
        const [first, last] = $selectedLetters(selection) ?? [0, 0]
        const followed = !caret || follows(first, last, flat.text.length)
        const place = $select(flat, at.from, at.to, format)
        if (isCodeAt(flat, at.from)) place.insertRawText(words)
        else {
          const block = lastOf(flat.blocks, ({ start }) => start <= at.from)
          const listed = $isListItemNode(block?.node)
          // A quote is plain text here, so each line needs its mark.
          const lead = listed
            ? ''
            : (/^(?:[ \t]*>[ \t]?)+/.exec(
                flat.text.slice(block?.start ?? 0, at.from),
              )?.[0] ?? '')
          // An empty item or quoted line would end the list.
          const lines = words.split(listed || lead ? /\n+/ : '\n')
          lines.forEach((line, index) => {
            const current = $getSelection()
            if (!$isRangeSelection(current)) return
            if (index > 0) current.insertParagraph()
            const next = $getSelection()
            const text = index > 0 ? lead + line : line
            if (text && $isRangeSelection(next)) next.insertText(text)
          })
        }
        const now = $flat()
        const added = now.text.length - flat.text.length
        end = at.to + added
        if (followed || !caret) return
        const moved = (offset: number) =>
          offset <= at.from ? offset : Math.max(offset, at.to) + added
        const back = $createRangeSelection()
        $pointAt(now, moved(caret.anchor), back.anchor)
        $pointAt(now, moved(caret.focus), back.focus)
        $setSelection(back)
      },
      {
        discrete: true,
        // Drawing the caret would take the keyboard from another field.
        tag: elsewhere
          ? [HISTORY_PUSH_TAG, SKIP_DOM_SELECTION_TAG]
          : HISTORY_PUSH_TAG,
      },
    )
    // Lexical reports a write that failed to nobody here, and takes it back.
    if (words !== '' && editor.getEditorState() === before) {
      throw new Error('the editor did not take the text')
    }
    return end
  }
}

/** Lexical keeps every node that a change leaves alone. */
const sameNodes = (a: EditorState, b: EditorState): boolean =>
  a._nodeMap.size === b._nodeMap.size &&
  [...a._nodeMap].every(([key, node]) => b._nodeMap.get(key) === node)

/** Follow words that were put in, and swap them, until they are changed. */
function putWords(
  editor: LexicalEditor,
  write: Write,
  text: string,
  range: Range,
): EditorWords {
  let at = range
  const read = () => editor.getEditorState().read(() => $flat().text)
  let whole = read()
  const shown = () => whole.slice(at.from, at.to)
  const wordings = new Map([[shown(), text]])
  const now = () => (at.to > at.from ? (wordings.get(shown()) ?? null) : null)
  // Undo and redo go back to exactly these drafts, node by node. Their letters
  // alone would not tell an "uh" that comes back from one the person typed.
  const states = [{ draft: editor.getEditorState(), at }]
  const listen = () =>
    editor.registerUpdateListener(({ editorState, prevEditorState, tags }) => {
      const next = editorState.read(() => $flat().text)
      if (next === whole) return
      const known = tags.has(HISTORIC_TAG)
        ? lastOf(states, ({ draft }) => sameNodes(draft, editorState))
        : undefined
      if (known) {
        at = known.at
        whole = next
        return
      }
      const change = changeOf(
        whole,
        next,
        prevEditorState.read($selectedLetters),
        editorState.read($selectedLetters),
      )
      at = followWords(at, change)
      whole = next
    })
  let stop = listen()
  return {
    text: now,
    replace(next) {
      if (now() === null) return
      stop()
      states.push({ draft: editor.getEditorState(), at })
      const { from, to } = at
      try {
        const end = write(
          next,
          at,
          (first, last) => first >= from && last <= to,
        )
        at = { from, to: end }
        whole = read()
        wordings.set(shown(), next)
        states.push({ draft: editor.getEditorState(), at })
      } finally {
        stop = listen()
      }
    },
    release: () => stop(),
  }
}

/** The caret or selection, or a place in the saved text, for text to come. */
export function holdLexicalPlace(
  editor: LexicalEditor,
  saved?: SavedPlace | null,
): EditorPlace {
  const read = <T>(run: (flat: Flat) => T) =>
    editor.getEditorState().read(() => run($flat()))
  const marked = editor.read(() => {
    const flat = $flat()
    const end = flat.text.length
    if (saved !== undefined) {
      const [start, stop] = saved
        ? [saved.start, saved.end].map((each) =>
            readBack(editor, flat, each, saved.behind),
          )
        : []
      return start && stop
        ? { text: flat.text, from: start.at, to: stop.at, format: start.format }
        : { text: flat.text, from: end, to: end, format: undefined }
    }
    const selection = $selectionOnPage(editor)
    const [from, to] = $selectedLetters(selection) ?? [end, end]
    const format = $isRangeSelection(selection) ? selection.format : undefined
    return { text: flat.text, from, to, format }
  })
  const { format } = marked
  let { text, from, to } = marked
  // A select-all is mostly left over from a copy: nobody wants it replaced.
  const whole = to > from && from === 0 && to === text.length
  if (whole) from = to
  const taken = text.slice(from, to)
  const stop = editor.registerUpdateListener(
    ({ editorState, prevEditorState }) => {
      const next = editorState.read(() => $flat().text)
      if (next === text) return
      const change = changeOf(
        text,
        next,
        prevEditorState.read($selectedLetters),
        editorState.read($selectedLetters),
      )
      const caret = from === to
      const start = amongFiles(text, next, from) ?? follow(from, change)
      to = caret
        ? start
        : Math.max(
            start,
            amongFiles(text, next, to) ?? follow(to, change, true),
          )
      from = start
      text = next
    },
  )
  const range = () =>
    text.slice(from, to) === taken ? { from, to } : { from: to, to }

  return {
    alive: () => editor.getRootElement() !== null,
    around() {
      const at = range()
      return {
        before: text.slice(0, at.from),
        after: text.slice(at.to),
        code: read((flat) => isCodeAt(flat, at.from)),
      }
    },
    insert(words) {
      const at = range()
      const put = writer(editor, format)
      // The caret goes along only for who left it there.
      const end = put(words, at, (first, last, length) =>
        whole
          ? first === 0 && last === length && last > 0
          : first === from && last === to,
      )
      return putWords(editor, put, words, { from: at.from, to: end })
    },
    saved() {
      const at = range()
      return {
        text: editor.getEditorState().read(() => $exportComposerMarkdown()),
        start: writtenAround(editor, at.from, format),
        end: writtenAround(editor, at.to, format),
        behind: read(
          (flat) =>
            new Set(
              flat.leaves.flatMap(({ node, start }) =>
                start >= at.to && $isAttachmentNode(node) ? [node.getId()] : [],
              ),
            ),
        ),
      }
    },
    release: stop,
  }
}
