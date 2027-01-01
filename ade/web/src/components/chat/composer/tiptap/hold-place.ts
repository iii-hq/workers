import type { Editor } from '@tiptap/core'
import type { Mark, Node as ProseMirrorNode } from '@tiptap/pm/model'
import {
  type EditorState,
  NodeSelection,
  TextSelection,
} from '@tiptap/pm/state'
import { buildTiptapContent } from '@/lib/composer-editor/from-markdown'
import {
  draftText,
  type OpenedDraft,
  openDraft,
} from '@/lib/composer-editor/opened-draft'
import { serializeEditorDoc } from '@/lib/composer-editor/to-markdown'
import { markAsClipboardEdit } from '@/lib/composer-editor/undo-grouping'
import {
  type Dictation,
  type EditorPlace,
  type EditorWords,
  markFor,
  type SavedPlace,
} from '@/lib/composer-place'
import { heardAs } from '@/lib/skill-phrases'
import { keepingSelection } from './draft'
import { COMPOSER_ATTACHMENT_NODE } from './nodes'
import { insertDraftText } from './paste'
import {
  blocksOf,
  followWords,
  insertLines,
  markPlace,
  readCaret,
  sharedMarks,
  takesLines,
} from './place'
import { inlineAt } from './place-lines'
import { ownAsDictated } from './skill-phrases'

/** What is written on either side of `from` to `to` once a word stands there. */
function writtenAround(
  { state }: Editor,
  at: number,
  marks: readonly Mark[],
): { before: string; after: string } {
  const { schema } = state
  const mark = markFor(serializeEditorDoc(state.doc).value)
  const doc = state.tr.insert(at, schema.text(mark, marks)).doc
  const [before, after = ''] = serializeEditorDoc(doc).value.split(mark)
  return { before, after }
}

/** Where `at` is in `doc`, and the style of the words there. */
function readBack(
  doc: ProseMirrorNode,
  { before, after }: { before: string; after: string },
  behind: ReadonlySet<string>,
): { pos: number; marks: readonly Mark[] } | null {
  let found: { pos: number; marks: readonly Mark[] } | null = null
  const mark = markFor(before + after)
  openDraft(doc.type.schema, before + mark + after).doc.descendants(
    (node, pos) => {
      const at = node.text?.indexOf(mark) ?? -1
      if (at >= 0) found = { pos: pos + at, marks: node.marks }
    },
  )
  if (!found) return null
  let { pos } = found as { pos: number }
  // The text has no letter for a chip.
  doc.descendants((node, chip) => {
    if (node.type.name !== COMPOSER_ATTACHMENT_NODE) return
    if (chip < pos || (chip === pos && !behind.has(node.attrs.id))) pos += 1
  })
  return pos <= doc.content.size
    ? { pos, marks: (found as { marks: readonly Mark[] }).marks }
    : null
}

/** Spoken words at `range`: lines are read as a draft is, where they can be. */
function writeWords(
  editor: Editor,
  text: string,
  range: { from: number; to: number },
  marks: readonly Mark[],
): void {
  if (!text.includes('\n') || !takesLines(editor, range.from)) {
    insertLines(editor, text, range, marks)
    return
  }
  const { tr } = editor.state
  editor.view.dispatch(
    tr.setSelection(TextSelection.create(tr.doc, range.from, range.to)),
  )
  insertDraftText(editor, text)
}

/** Blocks that are nothing but the words: others can be a list where these were a line. */
function rewriteBlocks(
  editor: Editor,
  text: string,
  { from, to }: { from: number; to: number },
): void {
  const { schema, tr } = editor.state
  const nodes = text.includes('\n')
    ? buildTiptapContent(text).map((each) => schema.nodeFromJSON(each))
    : [schema.nodes.paragraph.create(null, text ? schema.text(text) : null)]
  markAsClipboardEdit(tr, 'paste')
  editor.view.dispatch(tr.replaceWith(from, to, nodes))
}

/** Put them there and swap them for another wording, until they are changed. */
function putWords(
  editor: Editor,
  text: string,
  range: { from: number; to: number },
  write: () => void,
  /** Of dictation. Without it nobody knows whose words they are. */
  heard?: string,
): EditorWords {
  const wasLine = takesLines(editor, range.from)
  const kind = editor.state.doc.resolve(range.from).parent.type
  let words = followWords(editor, range, write)
  const said = heard === undefined ? undefined : heardAs(heard)
  const own = (was?: EditorState) => {
    const at = words.range()
    if (at && said) ownAsDictated(editor.view, at, said, was)
  }
  own()
  const wordings: Array<{ text: string; kinds: string; wording: string }> = []
  const remember = (wording: string) => {
    const look = words.look()
    if (look) wordings.push({ ...look, wording })
  }
  remember(text)
  const now = () => {
    const look = words.look()
    const same = wordings.filter((each) => each.text === look?.text)
    // Only a code block and the sentence in it look alike: the lines tell.
    const known = [...same].reverse().find(({ kinds }) => kinds === look?.kinds)
    return (known ?? same.at(-1))?.wording ?? null
  }
  return {
    text: now,
    replace(next) {
      readCaret(editor.view)
      const at = words.range()
      if (!at || now() === null) return
      const { from, to } = editor.state.selection
      const beside = from >= at.from && to <= at.to
      const { doc } = editor.state
      const $from = doc.resolve(at.from)
      const isLine =
        $from.depth === 1 &&
        $from.parent.type === kind &&
        $from.sameParent(doc.resolve(at.to))
      const blocks = wasLine && !isLine ? blocksOf(editor, at) : null
      // The line they stood in front of takes the sentence in again.
      const line =
        blocks && !next.includes('\n') && blocks.to < at.to
          ? { from: at.to, to: at.to }
          : null
      const swap = () =>
        line && blocks
          ? insertLines(editor, next, line, [], blocks)
          : blocks
            ? rewriteBlocks(editor, next, blocks)
            : writeWords(editor, next, at, sharedMarks(doc, at))
      words.release()
      const was = editor.state
      const over = line && blocks ? { from: blocks.from, to: at.to } : blocks
      words = followWords(editor, over ?? at, () =>
        keepingSelection(editor, swap),
      )
      own(was)
      remember(next)
      const end = words.range()?.to
      if (beside && end !== undefined) editor.commands.setTextSelection(end)
    },
    release: () => words.release(),
  }
}

/** Behind the chip that is selected: a press on one does that. */
function behindChip({ state }: Editor): number | null {
  const { selection } = state
  return selection instanceof NodeSelection && selection.node.isInline
    ? selection.to
    : null
}

/** The caret or selection, or a place in the saved text, for text to come. */
export function holdEditorPlace(
  editor: Editor,
  opened: () => OpenedDraft,
  saved?: SavedPlace | null,
): EditorPlace {
  if (saved === undefined) readCaret(editor.view)
  const { state } = editor
  const end = TextSelection.atEnd(state.doc).from
  const read =
    saved &&
    ([saved.start, saved.end].map((each) =>
      readBack(state.doc, each, saved.behind),
    ) as Array<ReturnType<typeof readBack>>)
  // The words would take the chip's place. It stays selected until they come:
  // without them nothing has happened, and the next key still finds it.
  const chip = saved === undefined ? behindChip(editor) : null
  const place = markPlace(
    editor,
    saved === undefined
      ? chip === null
        ? undefined
        : { from: chip, to: chip }
      : {
          from: read?.[0] && read[1] ? read[0].pos : end,
          to: read?.[0] && read[1] ? read[1].pos : end,
          marks: read?.[0]?.marks,
        },
  )
  return {
    alive: () => !editor.isDestroyed,
    around: () => place.around(),
    insert(text: string, dictation?: Dictation) {
      readCaret(editor.view)
      let range = place.range()
      const onChip = chip !== null && behindChip(editor) === range.from
      if (onChip) {
        editor.commands.setTextSelection(range.from)
        // Styled words show their marks to a caret, which moves all of it.
        const { from, to } = editor.state.selection
        range = { from, to }
      }
      const marks = place.marksAt(range)
      const write = () => writeWords(editor, text, range, marks)
      // The caret goes along only for who left it there.
      const put =
        onChip || place.followed()
          ? write
          : () => keepingSelection(editor, write)
      return putWords(editor, text, range, put, dictation?.heard)
    },
    saved() {
      const { doc } = editor.state
      const { from, to } = place.range()
      const marks = place.marksAt({ from, to })
      const behind = new Set<string>()
      doc.nodesBetween(to, doc.content.size, (node, pos) => {
        if (node.type.name === COMPOSER_ATTACHMENT_NODE && pos >= to) {
          behind.add(node.attrs.id)
        }
      })
      return {
        text: draftText(doc, opened()),
        start: writtenAround(editor, inlineAt(doc, from), marks),
        end: writtenAround(editor, inlineAt(doc, to), marks),
        behind,
      }
    },
    release: () => place.release(),
  }
}
