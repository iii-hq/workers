import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext'
import {
  $getRoot,
  $getSelection,
  $isElementNode,
  $isRangeSelection,
  $isTextNode,
  COMMAND_PRIORITY_HIGH,
  KEY_DOWN_COMMAND,
  KEY_ESCAPE_COMMAND,
  type LexicalEditor,
  type LexicalNode,
  type PointType,
  REDO_COMMAND,
  UNDO_COMMAND,
} from 'lexical'
import { useCallback, useEffect, useRef } from 'react'

type Trigger<Match> = (text: string, editor: LexicalEditor) => Match | null

/**
 * A menu's `trigger` that leaves out the signs its menu was closed on with
 * Escape. Else the next letter opens it again, and Enter picks a row instead of
 * sending. A sign stays closed for as long as it stands there: one that is
 * deleted and typed again opens the menu.
 */
export function useClosedSign<Match extends { leadOffset: number }>(
  trigger: Trigger<Match>,
  /** Asked at the Escape: is the menu on screen? */
  isShown: () => boolean,
  /** Where the open menu's sign is, when `trigger` alone doesn't find it. */
  openAt?: () => number | undefined,
): Trigger<Match> {
  const [editor] = useLexicalComposerContext()
  const signs = useRef(new ClosedSigns())
  const menu = useRef({ isShown, openAt })
  useEffect(() => {
    menu.current = { isShown, openAt }
  })

  useEffect(() => {
    const goesBack = () => {
      signs.current.goesBack = true
      return false
    }
    const off = [
      editor.registerUpdateListener(({ editorState }) =>
        editorState.read(() => signs.current.$follow()),
      ),
      editor.registerCommand(UNDO_COMMAND, goesBack, COMMAND_PRIORITY_HIGH),
      editor.registerCommand(REDO_COMMAND, goesBack, COMMAND_PRIORITY_HIGH),
      // An undo with nothing left to undo changes nothing: the next key is
      // typing again.
      editor.registerCommand(
        KEY_DOWN_COMMAND,
        () => {
          signs.current.goesBack = false
          return false
        },
        COMMAND_PRIORITY_HIGH,
      ),
      // Before the menu's own, which closes it.
      editor.registerCommand(
        KEY_ESCAPE_COMMAND,
        () => {
          const selection = $getSelection()
          if (!$isRangeSelection(selection) || !menu.current.isShown()) {
            return false
          }
          const node = selection.anchor.getNode()
          if (!$isTextNode(node)) return false
          const before = node.getTextContent().slice(0, selection.anchor.offset)
          const at =
            menu.current.openAt?.() ?? trigger(before, editor)?.leadOffset
          if (at !== undefined) signs.current.$close($placeOf(node) + at)
          return false
        },
        COMMAND_PRIORITY_HIGH,
      ),
    ]
    return () => {
      for (const stop of off) stop()
    }
  }, [editor, trigger])

  return useCallback(
    (text, instance) => {
      const match = trigger(text, instance)
      const selection = $getSelection()
      if (!match || !$isRangeSelection(selection)) return match
      // The menu's listener can come before the one above.
      signs.current.$follow()
      const at = $placeOf(selection.anchor.getNode()) + match.leadOffset
      return signs.current.has(at) ? null : match
    },
    [trigger],
  )
}

/** Where the closed signs stand in the draft's text, through its edits. */
class ClosedSigns {
  /** An undo or redo comes next: it can bring a closed sign back. */
  goesBack = false
  private places: number[] = []
  private text = ''
  /** What was selected in `text`: an edit replaces it. */
  private selected: readonly [number, number] | null = null
  /** The latest drafts with a closed sign. */
  private drafts: Array<{ text: string; places: number[] }> = []

  has(at: number): boolean {
    return this.places.includes(at)
  }

  $close(at: number): void {
    this.$follow()
    this.text = $getRoot().getTextContent()
    if (!this.has(at)) this.places.push(at)
    this.remember()
  }

  $follow(): void {
    if (this.drafts.length === 0) return
    const text = $getRoot().getTextContent()
    if (text !== this.text) {
      const { from, to } = this.$replaced(text)
      const shift = text.length - this.text.length
      this.places = this.places.flatMap((at) =>
        at < from ? at : at >= to ? at + shift : [],
      )
      this.text = text
      if (this.goesBack) {
        const known = this.drafts.find((draft) => draft.text === text)
        for (const at of known?.places ?? []) {
          if (!this.has(at)) this.places.push(at)
        }
      }
      this.goesBack = false
      this.remember()
    }
    const selection = $getSelection()
    this.selected =
      $isRangeSelection(selection) && !selection.isCollapsed()
        ? $ends(selection.anchor, selection.focus)
        : null
  }

  /** The part of the old text that the edit took the place of. */
  private $replaced(text: string): { from: number; to: number } {
    const old = this.text
    if (this.selected) {
      const [from, to] = this.selected
      if (text.startsWith(old.slice(0, from)) && text.endsWith(old.slice(to))) {
        return { from, to }
      }
    }
    // What stands behind the caret has not changed, unless something was
    // written elsewhere. The texts alone can't tell which of two equal signs
    // side by side is the new one.
    const selection = $getSelection()
    const caret =
      $isRangeSelection(selection) && selection.isCollapsed()
        ? $positionOf(selection.anchor)
        : null
    const behind = caret === null ? null : text.length - caret
    if (caret !== null && behind !== null && old.endsWith(text.slice(caret))) {
      const to = old.length - behind
      return { from: sameFront(old, text, Math.min(caret, to)), to }
    }
    const from = sameFront(old, text, Math.min(old.length, text.length))
    let to = old.length
    let end = text.length
    while (to > from && end > from && old[to - 1] === text[end - 1]) {
      to -= 1
      end -= 1
    }
    return { from, to }
  }

  private remember(): void {
    // The same words typed anew are a question of their own.
    const { text, places } = this
    const others = this.drafts.filter((draft) => draft.text !== text)
    this.drafts =
      places.length > 0
        ? [...others.slice(-99), { text, places: [...places] }]
        : others
  }
}

function sameFront(a: string, b: string, limit: number): number {
  let at = 0
  while (at < limit && a[at] === b[at]) at += 1
  return at
}

function $ends(a: PointType, b: PointType): [number, number] {
  const [from, to] = [$positionOf(a), $positionOf(b)]
  return from < to ? [from, to] : [to, from]
}

function $positionOf(point: PointType): number {
  const node = point.getNode()
  if (!$isElementNode(node)) return $placeOf(node) + point.offset
  const child = node.getChildAtIndex(point.offset)
  return child ? $placeOf(child) : $placeOf(node) + node.getTextContentSize()
}

/** Where a node starts in the root's text, which has two breaks between blocks. */
function $placeOf(node: LexicalNode): number {
  let at = 0
  for (let each: LexicalNode | null = node; each; each = each.getParent()) {
    for (const before of each.getPreviousSiblings()) {
      const isBlock = $isElementNode(before) && !before.isInline()
      at += before.getTextContentSize() + (isBlock ? 2 : 0)
    }
  }
  return at
}
