import { bindingMatchesEvent, type Platform } from '@/lib/keybindings/bindings'
import { KEYBINDINGS, resolveBindings } from '@/lib/keybindings/registry'

/**
 * Whether a key is a shortcut of the console's that the terminal leaves to it:
 * one that works while typing (the others would do nothing from in here), with ⌘
 * or as Ctrl+/. A shell knows Ctrl+/ as undo, which it also has on Ctrl+_; every
 * other chord with Ctrl or Alt goes to the program.
 */
export function isConsoleShortcut(
  event: KeyboardEvent,
  platform: Platform,
): boolean {
  const left = event.metaKey || (event.ctrlKey && event.key === '/')
  if (!left) return false
  return KEYBINDINGS.some(
    ({ scope, bindings, firesWhileTyping }) =>
      scope === 'global' &&
      firesWhileTyping &&
      resolveBindings(bindings, platform).some((binding) =>
        bindingMatchesEvent(binding, event, platform),
      ),
  )
}
