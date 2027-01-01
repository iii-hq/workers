import type { Editor, EditorEvents } from '@tiptap/core'
import { closeHistory } from '@tiptap/pm/history'
import type {
  Mark,
  Node as ProseMirrorNode,
  ResolvedPos,
  Schema,
} from '@tiptap/pm/model'
import {
  EditorState,
  NodeSelection,
  Selection,
  TextSelection,
  type Transaction,
} from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import type { RichDocMap } from '@/lib/composer-editor/doc-runs'
import type { ComposerListEdit } from '@/lib/composer-editor/list-continuation'
import { collapseShownMarkdownSource } from '@/lib/composer-editor/markdown-source-edits'
import {
  flatToMarkdown,
  flatToPm,
  markdownToFlat,
  pmToFlat,
  serializedMarkdownOffset,
} from '@/lib/composer-editor/offsets'
import { type OpenedDraft, openDraft } from '@/lib/composer-editor/opened-draft'
import { withSkillSpaces } from '@/lib/composer-editor/skill-space'
import {
  copiedLength,
  selectionAsDoc,
  serializeEditorDoc,
} from '@/lib/composer-editor/to-markdown'
import { COMPOSER_ATTACHMENT_NODE } from './nodes'

export type ChipPlacement = 'caret' | 'start' | 'end'

/** A message's words, and where each file's chip sits in them. */
export interface SentDraft {
  text: string
  chips: Array<{ id: string; offset: number }>
}

/** The chips in `doc`, in reading order. */
export function attachmentIds(doc: ProseMirrorNode): string[] {
  const ids: string[] = []
  doc.descendants((node) => {
    if (node.type.name === COMPOSER_ATTACHMENT_NODE) ids.push(node.attrs.id)
  })
  return ids
}

/**
 * The draft as a message: the document's own Markdown, which the chips' places
 * are measured in. What is saved meanwhile is `draftText`.
 */
export function sentDraft(
  doc: ProseMirrorNode,
  /** Only so much of the document's own Markdown. */
  length = Number.POSITIVE_INFINITY,
): SentDraft {
  const map = serializeEditorDoc(doc)
  const { text, at } = withSkillSpaces(map)
  return {
    text: text.slice(0, at(length)),
    chips: map.runs.flatMap((run) =>
      run.nodeName === COMPOSER_ATTACHMENT_NODE
        ? [
            {
              id: String(doc.nodeAt(run.pmPos)?.attrs.id ?? ''),
              offset: at(run.mdStart + run.openLen),
            },
          ]
        : [],
    ),
  }
}

/** What a copy of the selection brings: its text, and the chips in it. */
export function copiedDraft(
  doc: ProseMirrorNode,
  from: number,
  to: number,
): SentDraft {
  const part = selectionAsDoc(doc, from, to)
  return sentDraft(part, copiedLength(doc, to, part))
}

/** Where an offset in the document's own Markdown is in the document. */
function positionAt(map: RichDocMap, offset: number): number {
  return flatToPm(map, markdownToFlat(map, offset))
}

export function isBlank(doc: ProseMirrorNode): boolean {
  return (
    serializeEditorDoc(doc).value.trim() === '' &&
    attachmentIds(doc).length === 0
  )
}

/** Chips to insert, each followed by a space so typing carries on after it. */
function chipContent(
  schema: Schema,
  ids: readonly string[],
  spaced = true,
): ProseMirrorNode[] {
  const type = schema.nodes[COMPOSER_ATTACHMENT_NODE]
  return ids.flatMap((id) =>
    spaced ? [type.create({ id }), schema.text(' ')] : [type.create({ id })],
  )
}

/** The style two neighbours share; at the edge of styled words that is none. */
function sharedMarks(
  before: ProseMirrorNode | null,
  after: ProseMirrorNode | null,
): readonly Mark[] {
  return (before?.marks ?? []).filter((mark) =>
    mark.isInSet(after?.marks ?? []),
  )
}

const marksAround = ({ nodeBefore, nodeAfter }: ResolvedPos) =>
  sharedMarks(nodeBefore, nodeAfter)

/**
 * The style typing goes on in. `**bold|**` and `**bold**|` are one place in
 * the document, so the offset in the text says which of them is meant.
 */
function marksAtOffset(
  map: RichDocMap,
  offset: number,
  $pos: ResolvedPos,
): readonly Mark[] {
  for (const { mdStart, mdLen, openLen, closeLen } of map.runs) {
    if (openLen > 0 && offset === mdStart + openLen) {
      return $pos.nodeAfter?.marks ?? []
    }
    if (closeLen > 0 && offset === mdStart + mdLen - closeLen) {
      return $pos.nodeBefore?.marks ?? []
    }
  }
  return marksAround($pos)
}

/** A chip in the middle of styled words has their style, or it would part them. */
function putChip(tr: Transaction, at: number, id: string): void {
  const type = tr.doc.type.schema.nodes[COMPOSER_ATTACHMENT_NODE]
  tr.insert(at, type.create({ id }, null, marksAround(tr.doc.resolve(at))))
}

/**
 * A press on a chip selects it, and what goes in next would take its place: a
 * file gone without a word. It goes behind the chip. False: none is selected.
 */
export function leaveChip(view: EditorView): boolean {
  const { doc, selection, tr } = view.state
  if (!(selection instanceof NodeSelection) || !selection.node.isInline)
    return false
  view.dispatch(tr.setSelection(TextSelection.create(doc, selection.to)))
  return true
}

/** Put chips into the draft: at the caret, or in its first or last line. */
export function insertChips(
  editor: Editor,
  ids: readonly string[],
  placement: ChipPlacement,
  spaced = true,
): void {
  if (ids.length === 0) return
  if (placement === 'caret') leaveChip(editor.view)
  const { schema, doc, selection } = editor.state
  // In a code block a chip would read as code.
  if (placement === 'caret' && !selection.$from.parent.type.spec.code) {
    editor
      .chain()
      .command(({ tr }) => {
        closeHistory(tr)
        return true
      })
      // A chip would split shown Markdown, so it is read first.
      .command(collapseShownMarkdownSource)
      .command(({ tr }) => {
        const { $from, $to } = tr.selection
        const marks = sharedMarks($from.nodeBefore, $to.nodeAfter)
        const [chip, ...rest] = chipContent(schema, ids, spaced).map((node) =>
          node.mark(marks),
        )
        tr.replaceSelectionWith(chip, false)
        tr.insert(tr.selection.to, rest)
        return true
      })
      .scrollIntoView()
      .run()
    return
  }
  const nodes = chipContent(schema, ids, spaced)
  const tr = closeHistory(editor.state.tr)
  const atStart = placement === 'start'
  const edge = atStart ? doc.firstChild : doc.lastChild
  const outer = atStart ? 0 : doc.content.size
  if (edge?.type.name === 'paragraph') {
    tr.insert(atStart ? 1 : outer - 1, nodes)
  } else {
    tr.insert(outer, schema.nodes.paragraph.create(null, nodes))
  }
  if (!atStart) tr.setSelection(Selection.atEnd(tr.doc))
  editor.view.dispatch(tr.scrollIntoView())
}

/** A file's chip to open a draft with. */
export interface DraftChip {
  id: string
  /** Where it sat in the text; without one it leads the draft. */
  offset?: number
}

/** `text` with its chips, as what an unchanged draft is compared with. */
export function openWithChips(
  schema: Schema,
  text: string,
  chips: readonly DraftChip[],
): OpenedDraft {
  return { text, doc: withChips(openDraft(schema, text).doc, text, chips) }
}

/**
 * `doc`, read from `text`, with the chips at their places in it. One whose
 * place is inside a code block would read as code, so it leads.
 */
export function withChips(
  doc: ProseMirrorNode,
  text: string,
  chips: readonly DraftChip[],
): ProseMirrorNode {
  if (chips.length === 0) return doc
  const { schema } = doc.type
  const map = serializeEditorDoc(doc)
  const leading: string[] = []
  const placed: Array<{ id: string; at: number }> = []
  for (const { id, offset } of chips) {
    const at =
      offset === undefined
        ? null
        : positionAt(map, serializedMarkdownOffset(text, map.value, offset))
    if (at === null || doc.resolve(at).parent.type.spec.code) leading.push(id)
    else placed.push({ id, at })
  }
  const { tr } = EditorState.create({ doc })
  // Last first, so the positions before it stay valid.
  for (const { id, at } of placed.sort((a, b) => a.at - b.at).reverse()) {
    putChip(tr, at, id)
  }
  if (leading.length > 0) {
    const nodes = chipContent(schema, leading)
    if (tr.doc.firstChild?.type.name === 'paragraph') tr.insert(1, nodes)
    else tr.insert(0, schema.nodes.paragraph.create(null, nodes))
  }
  return tr.doc
}

/**
 * Put a draft into the editor as a fresh one: nothing before it can be undone.
 * Listeners hear of it as of any other change, so none keeps old positions.
 */
export function loadDraft(editor: Editor, { doc }: OpenedDraft): void {
  editor.view.updateState(
    EditorState.create({
      doc,
      selection: Selection.atEnd(doc),
      // What is typed after a styled word is not part of it.
      storedMarks: [],
      plugins: editor.state.plugins,
    }),
  )
  editor.emit('transaction', {
    editor,
    transaction: editor.state.tr.setMeta(DRAFT_LOADED, true),
    appendedTransactions: [],
  })
}

const DRAFT_LOADED = 'composerDraftLoaded'

/** Whether it put a whole draft in, which nobody is typing in yet. */
export function isDraftLoad(tr: Transaction): boolean {
  return tr.getMeta(DRAFT_LOADED) === true
}

/** Take chips out whose files are gone. It is no undo step of its own. */
export function removeChips(editor: Editor, ids: ReadonlySet<string>): void {
  const tr = editor.state.tr.setMeta('addToHistory', false)
  editor.state.doc.descendants((node, pos) => {
    if (node.type.name === COMPOSER_ATTACHMENT_NODE && ids.has(node.attrs.id)) {
      const at = tr.mapping.map(pos)
      tr.delete(at, at + node.nodeSize)
    }
  })
  if (tr.docChanged) editor.view.dispatch(tr)
}

/** The caret and selection as offsets in the Markdown that `sentDraft` gives. */
export function markdownSelection(state: EditorState) {
  const map = serializeEditorDoc(state.doc)
  const spaced = withSkillSpaces(map)
  const at = (pos: number) => spaced.at(flatToMarkdown(map, pmToFlat(map, pos)))
  return {
    value: spaced.text,
    start: at(state.selection.from),
    end: at(state.selection.to),
  }
}

/**
 * Apply an edit worked out on the Markdown (nesting a list item) in one undo
 * step. The document is built again from the new text; the files' chips have
 * no text to be built from, so they are put back at their places.
 */
export function applyMarkdownEdit(
  editor: Editor,
  edit: ComposerListEdit,
): void {
  const { schema, state } = editor
  const { text, chips } = sentDraft(state.doc)
  const { doc } = openDraft(
    schema,
    text.slice(0, edit.start) + edit.replacement + text.slice(edit.end),
  )
  const shift = edit.replacement.length - (edit.end - edit.start)
  const lines = edit.replacement.split('\n')
  // Inside the edit only what a line starts with changed (its indentation and
  // number), so a chip keeps its distance to the end of its line.
  const moved = (offset: number) => {
    if (offset >= edit.end) return offset + shift
    if (offset <= edit.start) return offset
    const before = text.slice(edit.start, offset).split('\n').length
    const toEnd = text.slice(offset, edit.end).split('\n')[0].length
    const lineEnd = lines.slice(0, before).join('\n').length
    const lineStart = lineEnd - (lines[before - 1]?.length ?? 0)
    return edit.start + Math.max(lineStart, lineEnd - toEnd)
  }
  const map = serializeEditorDoc(doc)
  const tr = closeHistory(state.tr)
  tr.replaceWith(0, state.doc.content.size, doc.content)
  // Last first, so the positions before it stay valid.
  for (const { id, offset } of [...chips].reverse()) {
    putChip(tr, positionAt(map, moved(offset)), id)
  }
  // The text has one place for both sides of a chip: the caret stays on its own.
  const chipsBefore = (pos: number) => {
    let before = 0
    state.doc.nodesBetween(0, pos, (node) => {
      if (node.type.name === COMPOSER_ATTACHMENT_NODE) before += 1
    })
    return before
  }
  const caret =
    positionAt(map, edit.cursorAfter) + chipsBefore(state.selection.to)
  tr.setSelection(TextSelection.create(tr.doc, caret))
  tr.setStoredMarks(marksAtOffset(map, edit.cursorAfter, tr.selection.$head))
  tr.setMeta(PLACES, (pos: number) => {
    // By the place behind the character: the one before it can be a line's end.
    const old = serializeEditorDoc(state.doc)
    const own = flatToMarkdown(old, pmToFlat(old, pos + 1))
    const offset = withSkillSpaces(old).at(own)
    return positionAt(map, moved(offset)) - 1 + chipsBefore(pos)
  })
  editor.view.dispatch(tr.scrollIntoView())
}

const PLACES = 'composerPlaces'

/**
 * Where the character that stood at a place is after an edit that built the
 * whole draft again; the edit's own mapping knows no place any more.
 */
export function placesAfter(
  tr: Transaction,
): ((pos: number) => number) | undefined {
  return tr.getMeta(PLACES)
}

const written = new WeakSet<Editor>()

/** Whether the caret is only away for text that comes in by itself. */
export function isWrittenElsewhere(editor: Editor): boolean {
  return written.has(editor)
}

/** Run `edit` and put the caret back where the person had it. */
export function keepingSelection(editor: Editor, edit: () => void): void {
  let kept = editor.state.selection.getBookmark()
  const follow = ({
    transaction,
    appendedTransactions,
  }: EditorEvents['transaction']) => {
    for (const { mapping } of [transaction, ...appendedTransactions]) {
      kept = kept.map(mapping)
    }
  }
  editor.on('transaction', follow)
  written.add(editor)
  try {
    edit()
  } finally {
    written.delete(editor)
    editor.off('transaction', follow)
  }
  const { doc, tr } = editor.state
  editor.view.dispatch(tr.setSelection(kept.resolve(doc)))
}

/** The caret to the end of the draft; `line` starts a new one if it must. */
export function caretToEnd(editor: Editor, line: boolean): void {
  const { state } = editor
  const { tr } = state
  // Blanks alone are no draft to write below.
  if (line && isBlank(state.doc)) {
    tr.replaceWith(
      0,
      state.doc.content.size,
      state.schema.nodes.paragraph.create(),
    )
    editor.view.dispatch(tr.setSelection(Selection.atEnd(tr.doc)))
    return
  }
  const last = state.doc.lastChild
  const empty = last?.type.name === 'paragraph' && last.content.size === 0
  if ((line && !empty) || last?.type.name !== 'paragraph') {
    tr.insert(state.doc.content.size, state.schema.nodes.paragraph.create())
  }
  editor.view.dispatch(tr.setSelection(Selection.atEnd(tr.doc)))
}
