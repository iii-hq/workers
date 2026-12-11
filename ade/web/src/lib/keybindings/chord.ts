import { formatBinding, shortcutPlatform } from './bindings'
import { bindingsFor, type KeybindingActionId } from './registry'

/**
 * A registry action's first chord as a tooltip spells it inside a `Kbd`:
 * `⌘K` on a Mac, `Ctrl+K` elsewhere. `null` when the action has no binding.
 */
export function shortcutChord(id: KeybindingActionId): string | null {
  const platform = shortcutPlatform()
  const binding = bindingsFor(id, platform)[0]
  if (!binding) return null
  const caps = formatBinding(binding, platform)
  return platform === 'mac' ? caps.join('') : caps.join('+')
}
