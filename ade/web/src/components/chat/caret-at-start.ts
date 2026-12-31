/**
 * Whether the caret stands before everything in the editor that `target` is
 * in. Read from the page, so it holds for every message box.
 */
export function isCaretAtStart(target: Element): boolean {
  const box = target.closest('[contenteditable="true"]')
  const selection = box?.ownerDocument.getSelection()
  if (!box || !selection?.isCollapsed || !selection.anchorNode) return false
  if (!box.contains(selection.anchorNode)) return false
  const before = box.ownerDocument.createRange()
  before.selectNodeContents(box)
  before.setEnd(selection.anchorNode, selection.anchorOffset)
  const passed = before.cloneContents()
  // A second block is a line above, also a blank one; a file's chip has a name.
  return passed.childNodes.length <= 1 && passed.textContent === ''
}
