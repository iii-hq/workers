import { useSyncExternalStore } from 'react'
import { insideDialog } from '@/hooks/use-keybindings'
import {
  type ModifierState,
  modifiersOf,
  type Platform,
  shortcutPlatform,
} from './bindings'
import { bindingsFor } from './registry'

/** So that a quick press of the shortcut never flashes the numbers. */
export const HELD_MS = 200

const NONE: ModifierState = {
  meta: false,
  ctrl: false,
  alt: false,
  shift: false,
}
const same = (a: ModifierState, b: ModifierState) =>
  a.meta === b.meta &&
  a.ctrl === b.ctrl &&
  a.alt === b.alt &&
  a.shift === b.shift

/**
 * Whether the keys of "Go to chat 1–9" are held, without a digit yet, for long
 * enough that the person looks for the number. The same keys with anything
 * else count as well, as in T3 Code: the hand is still on them.
 */
export function createHeldKeys(
  target: Window,
  platform: Platform = shortcutPlatform(),
) {
  const listeners = new Set<() => void>()
  let modifiers = NONE
  let shown = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const show = (next: boolean) => {
    if (shown === next) return
    shown = next
    for (const listener of listeners) listener()
  }
  const change = (next: ModifierState) => {
    if (same(modifiers, next)) return
    modifiers = next
    clearTimeout(timer)
    show(false)
    const wanted = bindingsFor('chat.selectByIndex', platform)[0]
    const held = wanted && modifiersOf(wanted, platform)
    if (held && same(held, next)) timer = setTimeout(() => show(true), HELD_MS)
  }
  const onKey = (event: KeyboardEvent) =>
    // Behind a dialog the shortcut does nothing either.
    change(
      insideDialog(event.target)
        ? NONE
        : {
            meta: event.metaKey,
            ctrl: event.ctrlKey,
            alt: event.altKey,
            shift: event.shiftKey,
          },
    )
  // Let go in another window, a key is never heard to come up.
  const onAway = () => change(NONE)
  return {
    subscribe(listener: () => void) {
      if (listeners.size === 0) {
        target.addEventListener('keydown', onKey, true)
        target.addEventListener('keyup', onKey, true)
        target.addEventListener('blur', onAway)
      }
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
        if (listeners.size > 0) return
        target.removeEventListener('keydown', onKey, true)
        target.removeEventListener('keyup', onKey, true)
        target.removeEventListener('blur', onAway)
        clearTimeout(timer)
        modifiers = NONE
        shown = false
      }
    },
    isShown: () => shown,
  }
}

let heldKeys: ReturnType<typeof createHeldKeys> | undefined

const held = () => {
  heldKeys ??= createHeldKeys(window)
  return heldKeys
}
const subscribe = (listener: () => void) => held().subscribe(listener)
const isShown = () => held().isShown()

export function useChatNumbersShown(): boolean {
  return useSyncExternalStore(subscribe, isShown, () => false)
}
