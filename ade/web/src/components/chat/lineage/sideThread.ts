/**
 * From T3 Code (packages/client-runtime/src/sideThread.ts and
 * apps/web/src/hooks/useSideThreadTrigger.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the kind of row names the plain click's place, since iii
 * has no setting for it; the right-click menu is the row's own.
 */
import type { KeyboardEvent, MouseEvent } from 'react'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import type { LineageRowKind } from './lineage-tree'

/**
 * `panel`: beside the chat somebody is reading. `main`: in the main chat, in
 * place of the one there.
 */
export type SideThreadOpenTarget = 'panel' | 'main'

/**
 * How the user asked to open a chat: a plain click or Enter, the same with the
 * modifier (or a middle click), or one of the two places named outright, as a
 * menu does.
 */
export type SideThreadOpenIntent =
  | 'primary'
  | 'alternate'
  | SideThreadOpenTarget

/**
 * Where a chat opens. The preference names the plain click's place and the
 * modifier takes the other.
 */
export function resolveSideThreadOpenTarget(input: {
  readonly preference: SideThreadOpenTarget
  readonly intent: SideThreadOpenIntent
}): SideThreadOpenTarget {
  switch (input.intent) {
    case 'primary':
      return input.preference
    case 'alternate':
      return input.preference === 'panel' ? 'main' : 'panel'
    default:
      return input.intent
  }
}

/**
 * T3 Code's rule: a chat this one started opens beside it; the parent or a
 * fork is where somebody goes on instead.
 */
export function openPlaceOf(kind: LineageRowKind): SideThreadOpenTarget {
  return kind === 'parent' || kind === 'fork' ? 'main' : 'panel'
}

/** What a click on such a row does, for its hover card. */
export function openHint(kind: LineageRowKind): string {
  const modifier = shortcutPlatform() === 'mac' ? '⌘' : 'Ctrl'
  return openPlaceOf(kind) === 'main'
    ? `Click opens it in the main chat, ${modifier} click beside this one.`
    : `Click opens it beside this chat, ${modifier} click in the main one.`
}

/** The intent of a click or a key press on a chat's row. */
function sideThreadOpenIntentOf(event: {
  readonly metaKey: boolean
  readonly ctrlKey: boolean
}): 'primary' | 'alternate' {
  return (shortcutPlatform() === 'mac' ? event.metaKey : event.ctrlKey)
    ? 'alternate'
    : 'primary'
}

/**
 * The handlers of a row that opens a chat: click and Enter open it in its
 * usual place, the modifier or a middle click in the other.
 */
export function sideThreadTrigger(
  open: (intent: SideThreadOpenIntent) => void,
) {
  return {
    onClick: (event: MouseEvent) => open(sideThreadOpenIntentOf(event)),
    // Middle button: keeps the browser's autoscroll from starting under the click.
    onMouseDown: (event: MouseEvent) => {
      if (event.button === 1) event.preventDefault()
    },
    onAuxClick: (event: MouseEvent) => {
      if (event.button !== 1) return
      event.preventDefault()
      open('alternate')
    },
    onKeyDown: (event: KeyboardEvent) => {
      if (
        event.key !== 'Enter' ||
        sideThreadOpenIntentOf(event) !== 'alternate'
      )
        return
      event.preventDefault()
      open('alternate')
    },
  }
}
