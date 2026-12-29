/*
 * Whether closing a form would lose what somebody typed in it. The Console's
 * dialogs ask this before a click beside them, or Escape, closes them; a
 * worker page with a sheet of its own asks the same here.
 *
 * A field counts once its text differs from what it was when the person came
 * to it, so typing something and taking it back leaves the form as easy to
 * close as before. Search fields never count: what is typed there is no work
 * to lose, and Escape is how a palette closes.
 */

const NOT_TEXT = new Set([
  'button',
  'checkbox',
  'color',
  'file',
  'hidden',
  'image',
  'radio',
  'range',
  'reset',
  'submit',
])

function isSearch(field) {
  const role = field.getAttribute('role')
  return (
    role === 'searchbox' ||
    role === 'combobox' ||
    field.getAttribute('type') === 'search' ||
    field.getAttribute('inputmode') === 'search' ||
    field.getAttribute('enterkeyhint') === 'search'
  )
}

/** The text field an event came from, if it is one that counts. */
function fieldOf(target) {
  if (!(target instanceof Element)) return null
  // An editor that reports for itself; its own hidden field says little.
  if (target.closest('[data-reports-typed-text]')) return null
  const field = target.matches('input, textarea')
    ? target
    : target.closest('[contenteditable]:not([contenteditable="false"])')
  if (!field || isSearch(field)) return null
  return field.matches('input') && NOT_TEXT.has(field.type) ? null : field
}

const textOf = (field) =>
  field.matches('input, textarea') ? field.value : (field.textContent ?? '')

export function createTypedText() {
  const before = new Map()
  const changed = new Set()
  const editors = new Set()
  return {
    has: () =>
      editors.size > 0 ||
      // A field that is gone still counts with its last text: an earlier step
      // of a form is lost with it like the one on screen.
      [...changed].some((field) => textOf(field) !== (before.get(field) ?? '')),
    clear() {
      before.clear()
      changed.clear()
      editors.clear()
    },
    came(target) {
      const field = fieldOf(target)
      if (field && !before.has(field)) before.set(field, textOf(field))
    },
    typed(target) {
      const field = fieldOf(target)
      if (field) changed.add(field)
    },
    report(editor, isChanged) {
      if (isChanged) editors.add(editor)
      else editors.delete(editor)
    },
  }
}
