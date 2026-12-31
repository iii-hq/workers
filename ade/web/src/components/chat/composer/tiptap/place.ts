import { type Editor, type EditorEvents, Extension } from '@tiptap/core'
import { Mark, type Node as ProseMirrorNode } from '@tiptap/pm/model'
import {
  type EditorState,
  Plugin,
  PluginKey,
  Selection,
  TextSelection,
  type Transaction,
} from '@tiptap/pm/state'
import type { Mapping } from '@tiptap/pm/transform'
import type { EditorView } from '@tiptap/pm/view'
import { renumberFollowingItems } from '@/lib/composer-editor/list-commands'
import { collapseShownMarkdownSource } from '@/lib/composer-editor/markdown-source-edits'
import { MARKDOWN_SOURCE_MARK } from '@/lib/composer-editor/rich-text'
import {
  isPasteTransaction,
  markAsClipboardEdit,
} from '@/lib/composer-editor/undo-grouping'
import type { PlaceAround } from '@/lib/composer-place'
import { inlineAt, lettersIn, sameLines, words } from './place-lines'

/** Marked stretches of the draft, by number; a caret is an empty one. */
export type Places = ReadonlyMap<
  number,
  {
    readonly from: number
    readonly to: number
    /** Words that were put there: what replaces them whole is in their place. */
    readonly words?: boolean
  }
>

const PLACES = new PluginKey<Places>('composerPlaces')

export const placesOf = (state: EditorState): Places =>
  PLACES.getState(state) ?? new Map()

export function setPlaces(tr: Transaction, places: Places): Transaction {
  return tr.setMeta(PLACES, places)
}

/**
 * The browser tells of a moved caret a moment later, and a press on the mic can
 * come before that: let ProseMirror look now, as it does before each key.
 */
export function readCaret(view: EditorView): void {
  if (view.isDestroyed || !view.hasFocus()) return
  // Not in ProseMirror's types, and it has no public way to ask for this.
  const { domObserver } = view as unknown as {
    domObserver?: { forceFlush?(always: boolean): void }
  }
  domObserver?.forceFlush?.(true)
}

/** Keeps each marked place where it is in the words while they change. */
export const ComposerPlacesExtension = Extension.create({
  name: 'composer-places',
  addProseMirrorPlugins: () => [
    new Plugin<Places>({
      key: PLACES,
      // A press takes the focus along, and without it ProseMirror looks no more.
      view: (view) => {
        const page = view.dom.ownerDocument
        const read = () => readCaret(view)
        page.addEventListener('pointerdown', read, true)
        return {
          destroy: () => page.removeEventListener('pointerdown', read, true),
        }
      },
      state: {
        init: () => new Map(),
        apply: (tr, places) => {
          const set: Places | undefined = tr.getMeta(PLACES)
          if (set) return set
          if (!tr.docChanged || places.size === 0) return places
          const nested = sameLines(tr)
          return new Map(
            [...places].map(([id, { from, to, words: placed }]) => {
              if (nested) {
                return [
                  id,
                  {
                    from: nested(from),
                    to: nested(to),
                    ...(placed ? { words: true } : {}),
                  },
                ]
              }
              // What is typed at the caret stays before the place.
              const start = tr.mapping.map(from, 1)
              const end = from === to ? start : tr.mapping.map(to, -1)
              // Gone: what came in their place, as an undo does, is theirs.
              if (placed && (start >= end || !words(tr.doc, start, end))) {
                const range = writtenRange(tr.mapping, { from, to })
                return [id, { ...range, words: true }]
              }
              return [
                id,
                {
                  from: Math.min(start, end),
                  to: end,
                  ...(placed ? { words: true } : {}),
                },
              ]
            }),
          )
        },
      },
    }),
  ],
})

let numbered = 0

function changePlaces(
  editor: Editor,
  next: (places: Map<number, Range & { words?: boolean }>) => void,
): void {
  if (editor.isDestroyed) return
  const places = new Map(placesOf(editor.state))
  next(places)
  editor.view.dispatch(setPlaces(editor.state.tr, places))
}

interface Range {
  from: number
  to: number
}

export interface MarkedPlace {
  /** The selection it was marked with is gone or changed: behind it. */
  range(): Range
  around(): PlaceAround
  /** The style of what goes there. */
  marksAt(range: Range): readonly Mark[]
  /** The caret is still where it was marked. */
  followed(): boolean
  release(): void
}

export function markPlace(
  editor: Editor,
  given?: Range & { marks?: readonly Mark[] },
): MarkedPlace {
  const { doc, selection, storedMarks } = editor.state
  const { from, to } = given ?? selection
  const taken = words(doc, from, to)
  // A select-all is mostly left over from a copy: nobody wants it replaced.
  const whole = taken !== '' && taken === words(doc, 0, doc.content.size)
  const start = whole ? TextSelection.atEnd(doc).from : inlineAt(doc, from)
  const range =
    whole || taken === ''
      ? { from: start, to: start }
      : { from: start, to: inlineAt(doc, to) }
  // Beside styled words one position is two places, told apart by the style.
  const style =
    given?.marks ??
    (whole || !selection.empty
      ? doc.resolve(range.from).marks()
      : (storedMarks ?? selection.$from.marks()))
  numbered += 1
  const id = numbered
  changePlaces(editor, (places) => places.set(id, range))
  const kept = whole ? '' : taken
  const unmarked = whole ? '' : lettersIn(doc)(from, to)
  const now = (): Range => {
    const { doc: current } = editor.state
    const at = placesOf(editor.state).get(id)
    if (!at) {
      const { from: end } = TextSelection.atEnd(current)
      return { from: end, to: end }
    }
    const first = inlineAt(current, at.from)
    return {
      from: first,
      to: at.to === at.from ? first : inlineAt(current, at.to),
    }
  }
  const rangeNow = (): Range => {
    const at = now()
    const { doc: current } = editor.state
    const same =
      words(current, at.from, at.to) === kept ||
      // The marks of a bold word are shown or not, by where the caret is.
      (unmarked !== '' && lettersIn(current)(at.from, at.to) === unmarked)
    return same ? at : { from: at.to, to: at.to }
  }
  return {
    range: rangeNow,
    around() {
      const { from: before, to: after } = rangeNow()
      const { doc: current } = editor.state
      return {
        before: words(current, 0, before),
        after: words(current, after, current.content.size),
        code: current.resolve(before).parent.type.spec.code === true,
      }
    },
    marksAt({ from: at, to: until }) {
      const { doc: current } = editor.state
      const $at = current.resolve(at)
      if (at !== until) return $at.marksAcross(current.resolve(until)) ?? []
      const beside = [$at.nodeBefore, $at.nodeAfter].some((node) =>
        Mark.sameSet(node?.marks ?? Mark.none, style),
      )
      return beside ? style : $at.marks()
    },
    followed() {
      const { selection: caret, doc: current } = editor.state
      if (whole) {
        const all = words(current, 0, current.content.size)
        return all !== '' && words(current, caret.from, caret.to) === all
      }
      const at = now()
      return (
        words(current, 0, caret.from) === words(current, 0, at.from) &&
        words(current, 0, caret.to) === words(current, 0, at.to)
      )
    },
    release: () => changePlaces(editor, (places) => places.delete(id)),
  }
}

/**
 * Where `range` is once `mapping` wrote into it. A step can put lines in with
 * the start or the end of the block they go to; a position in there would jump
 * to one side of all of it, so each end keeps its distance to that side.
 */
function writtenRange(mapping: Mapping, { from, to }: Range): Range {
  let [start, end] = [from, to]
  for (const map of mapping.maps) {
    // One step can write several pieces side by side, as an undo does.
    const starts: number[] = []
    const ends: number[] = []
    map.forEach((oldStart, oldEnd, newStart, newEnd) => {
      if (oldStart <= start && start <= oldEnd) {
        starts.push(Math.min(newStart + start - oldStart, newEnd))
      }
      if (oldStart <= end && end <= oldEnd) {
        ends.push(Math.max(newEnd - (oldEnd - end), newStart))
      }
    })
    start = starts.length > 0 ? Math.min(...starts) : map.map(start, -1)
    end = ends.length > 0 ? Math.max(...ends) : map.map(end, 1)
  }
  return { from: start, to: end }
}

/** Run `write`, which puts words at `over`, and follow them from then on. */
export function followWords(editor: Editor, over: Range, write: () => void) {
  numbered += 1
  const id = numbered
  let [start, end] = [over.from, over.to]
  let written = false
  const widen = ({
    transaction,
    appendedTransactions,
  }: EditorEvents['transaction']) => {
    const all = [transaction, ...appendedTransactions]
    // The caret goes there first, and Markdown can show or hide itself for it.
    if (!written && !all.some(isPasteTransaction)) {
      if (all.some(({ docChanged }) => docChanged)) {
        start = editor.state.selection.from
        end = editor.state.selection.to
      }
      return
    }
    for (const each of all) {
      const { mapping } = each
      if (!written) {
        written = isPasteTransaction(each)
        const range = writtenRange(mapping, { from: start, to: end })
        start = range.from
        end = range.to
        continue
      }
      // Markdown that is shown beside them is not theirs.
      start = mapping.map(start, 1)
      end = Math.max(start, mapping.map(end, -1))
    }
  }
  editor.on('transaction', widen)
  try {
    write()
  } finally {
    editor.off('transaction', widen)
  }
  changePlaces(editor, (places) =>
    places.set(id, { from: start, to: end, words: true }),
  )
  /** From the first letter to the last: the marks can be between two lines. */
  const range = (): Range | null => {
    const at = editor.isDestroyed ? null : placesOf(editor.state).get(id)
    if (!at) return null
    const { doc } = editor.state
    const $from = doc.resolve(at.from)
    const from = $from.parent.inlineContent
      ? at.from
      : Selection.near($from, 1).from
    const to = inlineAt(doc, at.to)
    return to > from ? { from, to } : null
  }
  return {
    range,
    /** What the box shows, a line each, and as what: a list, code. */
    look(): { text: string; kinds: string } | null {
      const at = range()
      if (!at) return null
      const { doc } = editor.state
      const kinds: string[] = []
      doc.nodesBetween(at.from, at.to, (node, _pos, parent) => {
        if (node.isTextblock)
          kinds.push(`${parent?.type.name}>${node.type.name}`)
      })
      return { text: words(doc, at.from, at.to), kinds: kinds.join() }
    },
    release: () => changePlaces(editor, (places) => places.delete(id)),
  }
}

/** The top-level blocks that hold `range` and nothing else; null if there is more in them. */
export function blocksOf(
  { state: { doc } }: Editor,
  { from, to }: Range,
): Range | null {
  const [$from, $to] = [doc.resolve(from), doc.resolve(to)]
  const first = $from.node(1)
  const last = $to.node(1)
  // Lines in front of a block end where it begins, and are blocks of their own.
  const infront =
    $to.depth === 1 && $to.parentOffset === 0 && $from.before(1) < $to.before(1)
  if (infront && words(doc, $from.start(1), from) === '') {
    return { from: $from.before(1), to: $to.before(1) }
  }
  const only =
    words(doc, $from.start(1), from) === '' &&
    words(doc, to, $to.end(1)) === '' &&
    first !== undefined &&
    last !== undefined
  return only ? { from: $from.before(1), to: $to.after(1) } : null
}

const itemAt = ({ $from }: Selection) =>
  $from.depth > 1 && ['listItem', 'taskItem'].includes($from.node(-1).type.name)
    ? $from.node(-1).type.name
    : null

/** Lines there are read as a draft is; in a list or quote they go on with it. */
export function takesLines({ state }: Editor, at: number): boolean {
  const $at = state.doc.resolve(at)
  if ($at.parent.type.spec.code) return false
  for (let { depth } = $at; depth > 0; depth -= 1) {
    const { name } = $at.node(depth).type
    if (['listItem', 'taskItem', 'blockquote'].includes(name)) return false
  }
  return true
}

/** The caret behind a line that `tr` breaks there, in a list with its numbers. */
function breakLine(tr: Transaction): void {
  const { $from } = tr.selection
  const item = itemAt(tr.selection)
  tr.split($from.pos, item ? 2 : 1)
  const at = Selection.near(tr.doc.resolve($from.pos + 1), 1).from
  tr.setSelection(TextSelection.create(tr.doc, at))
  if (!item) return
  const $at = tr.doc.resolve(at)
  const list = $at.node(-2)
  const index = $at.index(-2)
  if (item === 'taskItem' && $at.node(-1).attrs.checked) {
    tr.setNodeAttribute($at.before(-1), 'checked', false)
  }
  const { marker } = list.child(index - 1).attrs
  if (list.type.name === 'orderedList' && typeof marker === 'string') {
    renumberFollowingItems(tr, $at.before(-2), index - 1, marker)
  }
}

/** The style all the words there have. */
export function sharedMarks(
  doc: ProseMirrorNode,
  { from, to }: Range,
): readonly Mark[] {
  let shared: readonly Mark[] | null = null
  doc.nodesBetween(from, to, (node, pos) => {
    // A space at the edge was often left out when they were styled.
    const there = node.text?.slice(Math.max(0, from - pos), to - pos)
    if (!there?.trim()) return
    shared = shared
      ? shared.filter((mark) => mark.isInSet(node.marks))
      : node.marks
  })
  return shared ?? []
}

/**
 * Lines that were items became one: it is the first one again, done or not,
 * and what follows counts on from it.
 */
function restoreItem(tr: Transaction, was: ProseMirrorNode | null): void {
  const { $from } = tr.selection
  if (!was || itemAt(tr.selection) !== was.type.name) return
  tr.setNodeMarkup($from.before(-1), undefined, was.attrs)
  const { marker } = was.attrs
  if ($from.node(-2).type.name === 'orderedList' && typeof marker === 'string')
    renumberFollowingItems(tr, $from.before(-2), $from.index(-2), marker)
}

/** Spoken words in the style of the place; its lines stay in the list or quote. */
export function insertLines(
  editor: Editor,
  text: string,
  { from, to }: Range,
  marks: readonly Mark[],
  /** Blocks in front of the line at `from`, which go in the same step. */
  drop?: Range,
): void {
  const code = editor.state.doc.resolve(from).parent.type.spec.code === true
  // An empty item would end the list, as Enter in one does.
  const lines = code ? [text] : text.split(/\n+/)
  const { schema } = editor.state
  editor
    .chain()
    .command(({ tr }) => {
      markAsClipboardEdit(tr, 'paste')
      if (drop) tr.delete(drop.from, drop.to)
      tr.setSelection(
        TextSelection.create(tr.doc, tr.mapping.map(from), tr.mapping.map(to)),
      )
      const { $from, $to } = tr.selection
      const joined = itemAt(tr.selection) !== null && !$from.sameParent($to)
      const item = joined ? $from.node(-1) : null
      // `deleteSelection` would take a list whose items are all in it.
      tr.delete($from.pos, $to.pos)
      restoreItem(tr, item)
      return true
    })
    // Shown Markdown is read first, or each line would keep one delimiter.
    .command((props) => {
      if (lines.length > 1) collapseShownMarkdownSource(props)
      return true
    })
    .command(({ tr }) => {
      lines.forEach((line, index) => {
        if (index > 0) breakLine(tr)
        if (line === '') return
        const at = tr.selection.from
        const shown = marks.filter(
          (mark) =>
            lines.length === 1 || mark.type.name !== MARKDOWN_SOURCE_MARK,
        )
        tr.insert(at, schema.text(line, code ? [] : shown))
        tr.setSelection(TextSelection.create(tr.doc, at + line.length))
      })
      return true
    })
    .scrollIntoView()
    .run()
}
