import {
  $getEditor,
  $getSelection,
  $isRangeSelection,
  $isTextNode,
  type LexicalEditor,
  type TextNode,
} from 'lexical'

type Trigger = (
  text: string,
  editor: LexicalEditor,
) => { leadOffset: number } | null

/**
 * The letters a picked row replaces, from the trigger to the caret. Lexical
 * hands over as many as its menu last knew of (`known`), and it learns of new
 * ones only when the page has time: Enter right behind the last letter left
 * "/mo" of "/mod" in the message.
 */
export function $typedWord(
  known: TextNode | null,
  trigger: Trigger,
): TextNode | null {
  // None at all when it knew of more than there is now.
  const word = known ?? $upToCaret()
  if (!word) return null
  const sibling = word.getPreviousSibling()
  const before = $isTextNode(sibling) && sibling.isSimpleText() ? sibling : null
  const lead = before?.getTextContentSize() ?? 0
  const start = trigger(
    (before?.getTextContent() ?? '') + word.getTextContent(),
    $getEditor(),
  )?.leadOffset
  if (start === undefined) return known
  // It took some from before them.
  if (start > lead) return word.splitText(start - lead)[1]
  const missed = start === 0 ? before : before?.splitText(start)[1]
  if (start < lead && missed) {
    word.setTextContent(missed.getTextContent() + word.getTextContent())
    missed.remove()
  }
  return word
}

function $upToCaret(): TextNode | null {
  const selection = $getSelection()
  if (!$isRangeSelection(selection) || !selection.isCollapsed()) return null
  const { anchor } = selection
  const node = anchor.getNode()
  if (!$isTextNode(node) || !node.isSimpleText() || anchor.offset === 0) {
    return null
  }
  return node.splitText(anchor.offset)[0]
}
