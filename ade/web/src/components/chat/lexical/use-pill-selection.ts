import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext'
import { useLexicalNodeSelection } from '@lexical/react/useLexicalNodeSelection'
import { CLICK_COMMAND, COMMAND_PRIORITY_LOW, type NodeKey } from 'lexical'
import { type RefObject, useEffect, useRef } from 'react'

/**
 * Selection for an inline decorator pill (a function mention, a slash
 * command): a click on the pill selects it — shift-click toggles — so it can
 * be cut, copied, pasted or deleted as one token. Lexical does the deleting,
 * of this pill and of whatever else is selected with it. Returns the
 * click-target ref the pill must carry (the `CLICK_COMMAND` hit-test is scoped
 * to it) and whether it is currently selected.
 */
export function usePillSelection(nodeKey: NodeKey): {
  pillRef: RefObject<HTMLSpanElement | null>
  isSelected: boolean
} {
  const [editor] = useLexicalComposerContext()
  const [isSelected, setSelected, clearSelection] =
    useLexicalNodeSelection(nodeKey)
  const pillRef = useRef<HTMLSpanElement | null>(null)

  useEffect(() => {
    return editor.registerCommand(
      CLICK_COMMAND,
      (event: MouseEvent) => {
        const target = event.target as Node | null
        if (!pillRef.current || !target || !pillRef.current.contains(target)) {
          return false
        }
        /* preventDefault keeps the caret from landing inside the decorator
             host; Lexical would otherwise place selection just before/after
             the pill and fight our node selection. */
        event.preventDefault()
        if (event.shiftKey) {
          setSelected(!isSelected)
        } else {
          clearSelection()
          setSelected(true)
        }
        return true
      },
      COMMAND_PRIORITY_LOW,
    )
  }, [editor, isSelected, setSelected, clearSelection])

  return { pillRef, isSelected }
}
