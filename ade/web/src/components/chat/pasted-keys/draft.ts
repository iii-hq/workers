import { $isCodeNode } from '@lexical/code-core'
import {
  $createParagraphNode,
  $getRoot,
  $getSelection,
  $isParagraphNode,
  $isRangeSelection,
  $isTextNode,
  type LexicalEditor,
} from 'lexical'
import { joinsReference } from '@/lib/pasted-keys/store'

/** Insert at the caret for /secret, otherwise below any code or list. */
export function writeReference(
  editor: LexicalEditor | null,
  text: string,
  atCaret = false,
) {
  editor?.update(
    () => {
      const caret = $getSelection()
      if (atCaret && $isRangeSelection(caret) && caret.isCollapsed()) {
        const { anchor } = caret
        const node = anchor.getNode()
        if (!$isCodeNode(node.getTopLevelElement())) {
          const words = $isTextNode(node) ? node.getTextContent() : ''
          const before = words.slice(0, anchor.offset)
          const after = words.slice(anchor.offset)
          const gap = joinsReference(before) ? ' ' : ''
          caret.insertRawText(`${gap}${text}${/^\s/.test(after) ? '' : ' '}`)
          return
        }
      }
      const root = $getRoot()
      if (!$isParagraphNode(root.getLastChild())) {
        root.append($createParagraphNode())
      }
      const words = root.getLastChild()?.getTextContent() ?? ''
      const gap = joinsReference(words) ? ' ' : ''
      root.selectEnd().insertRawText(`${gap}${text} `)
    },
    { discrete: true },
  )
  editor?.focus()
}
