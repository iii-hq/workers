import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext'
import {
  $getNodeByKey,
  $getSelection,
  $isRangeSelection,
  $isTextNode,
  COMMAND_PRIORITY_HIGH,
  KEY_ESCAPE_COMMAND,
  type LexicalEditor,
  type NodeKey,
  type TextNode,
} from 'lexical'
import { type RefObject, useCallback, useEffect, useRef } from 'react'

type Trigger<Match> = (text: string, editor: LexicalEditor) => Match | null

/** A sign whose menu was closed, and the text it stands in. */
interface ClosedSign {
  key: NodeKey
  at: number
  text: string
  /** The selection has it: what changes the text next takes it out. */
  selected: boolean
}

/**
 * A menu's `trigger` that leaves out the signs its menu was closed on with
 * Escape. Else the next letter opens it again, and Enter picks a row instead of
 * sending. A sign stays closed for as long as it stands there: one that is
 * deleted and typed again opens the menu.
 */
export function useClosedSign<Match extends { leadOffset: number }>(
  trigger: Trigger<Match>,
  openRef: RefObject<boolean>,
  /** Where the open menu's sign is, when `trigger` alone doesn't find it. */
  openAt?: () => number | undefined,
): Trigger<Match> {
  const [editor] = useLexicalComposerContext()
  const closed = useRef<ClosedSign[]>([])
  const openAtRef = useRef(openAt)
  useEffect(() => {
    openAtRef.current = openAt
  })

  useEffect(() => {
    const follow = () => {
      if (closed.current.length > 0) closed.current = $follow(closed.current)
    }
    const offUpdate = editor.registerUpdateListener(({ editorState }) =>
      editorState.read(follow),
    )
    // Before the menu's own, which closes it.
    const offEscape = editor.registerCommand(
      KEY_ESCAPE_COMMAND,
      () => {
        const selection = $getSelection()
        if (!openRef.current || !$isRangeSelection(selection)) return false
        const { offset } = selection.anchor
        const node = selection.anchor.getNode()
        if (!$isTextNode(node)) return false
        const text = node.getTextContent()
        const at =
          openAtRef.current?.() ??
          trigger(text.slice(0, offset), editor)?.leadOffset
        if (at !== undefined) {
          follow()
          const key = node.getKey()
          closed.current.push({ key, at, text, selected: false })
        }
        return false
      },
      COMMAND_PRIORITY_HIGH,
    )
    return () => {
      offUpdate()
      offEscape()
    }
  }, [editor, openRef, trigger])

  return useCallback(
    (text, instance) => {
      const match = trigger(text, instance)
      if (!match || closed.current.length === 0) return match
      // The menu's listener can come before the one above.
      closed.current = $follow(closed.current)
      const selection = $getSelection()
      const key = $isRangeSelection(selection) && selection.anchor.key
      return closed.current.some(
        (sign) => sign.key === key && sign.at === match.leadOffset,
      )
        ? null
        : match
    },
    [trigger],
  )
}

function $follow(signs: readonly ClosedSign[]): ClosedSign[] {
  return signs.flatMap((sign) => {
    const node = $getNodeByKey(sign.key)
    if (!$isTextNode(node)) return []
    const text = node.getTextContent()
    const at = text === sign.text ? sign.at : movedTo(sign, text)
    if (at === null) return []
    return { key: sign.key, at, text, selected: $isSelected(node, at) }
  })
}

/** Where the sign is in the changed text; null when it was taken out. */
function movedTo({ at, text: old, selected }: ClosedSign, text: string) {
  if (selected) return null
  const shorter = Math.min(old.length, text.length)
  let front = 0
  while (front < shorter && old[front] === text[front]) front += 1
  if (at < front) return at
  let back = 0
  while (
    back < shorter - front &&
    old[old.length - 1 - back] === text[text.length - 1 - back]
  ) {
    back += 1
  }
  return at >= old.length - back ? at + text.length - old.length : null
}

function $isSelected(node: TextNode, at: number): boolean {
  const selection = $getSelection()
  if (!$isRangeSelection(selection) || selection.isCollapsed()) return false
  if (!selection.getNodes().some((each) => each.is(node))) return false
  const { anchor, focus } = selection
  const [start, end] = selection.isBackward()
    ? [focus, anchor]
    : [anchor, focus]
  const from = start.key === node.getKey() ? start.offset : 0
  const to = end.key === node.getKey() ? end.offset : Number.POSITIVE_INFINITY
  return from <= at && at < to
}
