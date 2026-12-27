import {
  bindingMatchesEvent,
  digitFromEvent,
  type Platform,
} from '@/lib/keybindings/bindings'
import { KEYBINDINGS, resolveBindings } from '@/lib/keybindings/registry'

/**
 * Whether a key is one of the console's own that no program in a terminal can
 * miss: any with ⌘, and Ctrl with a digit, a comma or a slash. Chords a shell
 * knows (Ctrl+T, Ctrl+W, Ctrl+K off a Mac, everything with Alt) stay with it.
 */
export function isConsoleShortcut(
  event: KeyboardEvent,
  platform: Platform,
): boolean {
  const free =
    event.metaKey ||
    (event.ctrlKey && !event.altKey && /^[1-9,/]$/.test(event.key))
  if (!free) return false
  return KEYBINDINGS.some(
    ({ scope, bindings, digitIndex }) =>
      scope === 'global' &&
      resolveBindings(bindings, platform).some((binding) =>
        // Stored for one digit, meant for all nine.
        bindingMatchesEvent(
          digitIndex
            ? binding.replace('1', digitFromEvent(event) ?? '1')
            : binding,
          event,
          platform,
        ),
      ),
  )
}
