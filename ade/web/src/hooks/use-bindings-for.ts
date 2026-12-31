import { useSyncExternalStore } from 'react'
import { type Platform, shortcutPlatform } from '@/lib/keybindings/bindings'
import { shortcutChord } from '@/lib/keybindings/chord'
import { subscribeOwnKeys } from '@/lib/keybindings/own-keys'
import {
  bindingsFor,
  hoverTitle,
  type KeybindingActionId,
} from '@/lib/keybindings/registry'

/** The keys an action has now, for a control that names them all the time. */
export function useBindingsFor(
  id: KeybindingActionId,
  platform: Platform = shortcutPlatform(),
): readonly string[] {
  const read = () => bindingsFor(id, platform)
  return useSyncExternalStore(subscribeOwnKeys, read, read)
}

/** The keys as a hint prints them. */
export function useShortcutChord(id: KeybindingActionId) {
  const read = () => shortcutChord(id)
  return useSyncExternalStore(subscribeOwnKeys, read, read)
}

export function useHoverTitle(text: string, id: KeybindingActionId): string {
  const read = () => hoverTitle(text, id)
  return useSyncExternalStore(subscribeOwnKeys, read, read)
}
