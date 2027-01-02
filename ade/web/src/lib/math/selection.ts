const FORMULA = '[data-math-source]'

function formulaOf(node: Node): Element | null {
  const element = node instanceof Element ? node : node.parentElement
  return element?.closest(FORMULA) ?? null
}

/**
 * A copy of what is selected with each formula as it was written, or null
 * when there is none in it. Any part of a formula stands for all of it.
 * Firefox has several ranges where something between can't be selected.
 */
function withFormulasAsWritten(selection: Selection): HTMLElement | null {
  if (!document.querySelector(FORMULA)) return null
  const copy = document.createElement('div')
  let copied: Element | null = null
  for (let i = 0; i < selection.rangeCount; i++) {
    const selected = selection.getRangeAt(i)
    const range = selected.cloneRange()
    const first = formulaOf(selected.startContainer)
    const last = formulaOf(selected.endContainer)
    if (last) range.setEndAfter(last)
    if (first && first === copied) range.setStartAfter(first)
    else if (first) range.setStartBefore(first)
    copy.append(range.cloneContents())
    copied = last
  }
  const formulas = copy.querySelectorAll<HTMLElement>(FORMULA)
  if (formulas.length === 0) return null
  for (const formula of formulas) {
    formula.textContent = formula.dataset.mathSource ?? ''
    formula.removeAttribute('data-math-source')
    formula.style.whiteSpace = 'pre-wrap'
  }
  return copy
}

/**
 * Text and markup of a selection with a formula in it; null without one, when
 * the browser's own are right. It would read a formula's letters twice, once
 * from the drawing and once from what a screen reader gets.
 */
function readSelection(
  selection: Selection,
): { text: string; html: string } | null {
  const copy = withFormulasAsWritten(selection)
  if (!copy) return null
  // Only what is on the page has styles, and the lines `innerText` keeps.
  copy.style.cssText = 'position:fixed;top:0;left:-9999px;width:60rem'
  copy.setAttribute('aria-hidden', 'true')
  // A second one would start on its own.
  for (const frame of copy.querySelectorAll('iframe')) frame.remove()
  document.body.append(copy)
  try {
    // As the browser does, without what can't be selected.
    for (const element of copy.querySelectorAll('*')) {
      const style = getComputedStyle(element)
      if (
        style.getPropertyValue('user-select') === 'none' ||
        style.getPropertyValue('-webkit-user-select') === 'none'
      ) {
        element.remove()
      }
    }
    return {
      text: copy.innerText ?? copy.textContent ?? '',
      html: copy.innerHTML,
    }
  } finally {
    copy.remove()
  }
}

/** `selection.toString()`, with formulas as they were written. */
export function selectedText(selection: Selection): string {
  return readSelection(selection)?.text ?? selection.toString()
}

/** Copies what `selectedText` gives. */
export function copyFormulasAsWritten(event: ClipboardEvent): void {
  if (event.defaultPrevented || !event.clipboardData) return
  const { target } = event
  // A field copies its own selection, not the page's.
  if (target instanceof Element && target.closest('input, textarea')) return
  const selection = document.getSelection()
  if (!selection || selection.isCollapsed) return
  const read = readSelection(selection)
  if (!read) return
  event.clipboardData.setData('text/plain', read.text)
  event.clipboardData.setData('text/html', read.html)
  event.preventDefault()
}
