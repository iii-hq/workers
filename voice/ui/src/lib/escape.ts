/**
 * Escape throws the running dictation away, and does nothing else then: who
 * acts on the key claims it (`preventDefault`), and nobody acts on one that is
 * claimed. What is open in front goes first, the console's Stop comes last.
 * After T3 Code's `apps/web/src/speech/useDictationShortcut.ts`, see
 * `THIRD_PARTY_NOTICES.md`.
 */

interface Dictating {
  running(): boolean
  discard(): void
  /** Whether the words are for a box in this dialog, or for this terminal. */
  isFor(place: Element): boolean
  /** A hint is all that is open: it goes with the key as well, but is nothing the key was meant for. */
  onlyHint(): boolean
  /** Remembers what has the focus; the answer gives it back. */
  holdFocus(): () => void
}

/** Whether a tooltip is open and nothing else is. The mouse that pressed the mic stands on one. */
export function onlyHintOpen(): boolean {
  if (!document.querySelector('[data-slot="tooltip-content"]')) return false
  const page = document.getElementById('root')
  return ![...document.querySelectorAll('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')]
    // A list can be a part of the page, as the new pane's is; one that opened hangs outside of it.
    .some((open) => open.getClientRects().length > 0 && !(open.getAttribute('role') === 'listbox' && page?.contains(open)))
}

/** The handler for a keydown on the window, in its capture phase: it must see the key before anybody else. */
export function createEscape(dictation: Dictating): (event: KeyboardEvent) => void {
  const take = (event: KeyboardEvent, focusAgain: () => void) => {
    event.preventDefault()
    dictation.discard()
    // The console's message box lets go of the focus on Escape, and what is typed next goes nowhere.
    focusAgain()
  }
  return (event) => {
    if (event.key !== 'Escape' || event.repeat) return
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    // The input method's own Escape; some browsers only say so by the code.
    if (event.isComposing || event.keyCode === 229 || !dictation.running()) return
    const target = event.target as Element | null
    const terminal = target?.closest?.('.xterm')
    const place = terminal ?? target?.closest?.('[role="dialog"]')
    const focusAgain = dictation.holdFocus()
    if (place && dictation.isFor(place)) {
      // The first press is for the dictation, the next one for the dialog or the program in the terminal.
      event.stopPropagation()
      take(event, focusAgain)
      return
    }
    // A terminal the words aren't for keeps its key, as it keeps every other.
    if (terminal) return
    if (dictation.onlyHint()) {
      // Now, and not at the end: a button with a hint that has the focus lets the key go no further.
      take(event, () => window.setTimeout(focusAgain, 0))
      return
    }
    // Added for this press alone, so it runs last on the document: after all that is open there,
    // and before the console's shortcuts on the window.
    const last = (now: KeyboardEvent) => {
      if (now === event && !now.defaultPrevented && dictation.running()) take(now, focusAgain)
    }
    document.addEventListener('keydown', last, { once: true })
    window.setTimeout(() => document.removeEventListener('keydown', last), 0)
  }
}
