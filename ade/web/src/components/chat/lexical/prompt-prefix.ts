import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isParagraphNode,
} from 'lexical'
import { prefixIn, promptPrefix } from '@/lib/prompt-words'

/**
 * Writes a word that sets the model's effort in front of the draft, or takes it
 * away (`null`). The other nodes stay, and with them the chips and the caret.
 */
export function $setPromptPrefix(
  word: string | null,
  words: readonly string[],
): void {
  const root = $getRoot()
  const first = root.getFirstChild()
  const old = $isParagraphNode(first) && prefixIn(first.getTextContent(), words)
  if (old) {
    let at = 0
    for (const node of first.getAllTextNodes()) {
      const size = node.getTextContentSize()
      const from = Math.max(old.start - at, 0)
      const to = Math.min(old.end - at, size)
      at += size
      if (from < to) node.splitText(from, to)[from > 0 ? 1 : 0].remove()
    }
    for (
      let line = root.getFirstChild();
      $isParagraphNode(line) && line.isEmpty() && root.getChildrenSize() > 1;
      line = root.getFirstChild()
    )
      line.remove()
  }
  if (!word) return
  const line = $createParagraphNode()
  line.append($createTextNode(promptPrefix(word)))
  const next = root.getFirstChild()
  if (next) next.insertBefore(line)
  else root.append(line)
}
