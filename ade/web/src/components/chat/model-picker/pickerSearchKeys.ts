/**
 * The keys of the picker's search field: Left and Shift+Tab to the rail, Right
 * at the end of the text to the effort, Enter on the highlighted row.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type { KeyboardEvent, RefObject } from 'react'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import type { ProviderInstanceId } from './lib/types'
import { parseModelPickerModelKey } from './modelPickerKeys'

export function pickerSearchKeys(input: {
  query: string
  /** The row the arrows or the search are on; none right after opening. */
  highlighted: RefObject<string | null>
  /** The first row of a search, for Enter when nothing is highlighted yet. */
  firstMatch: string | null
  activeModelKey: string | null
  onActivate: (key: string, additive: boolean) => void
  onClose: (() => void) | undefined
  /** False when the model can't be picked. */
  onPick: (slug: string, instanceId: ProviderInstanceId) => boolean
  onFocusEffort: (() => void) | undefined
  /** False without a rail to go to: the key does what it always does. */
  onFocusRail: (backwards: boolean) => boolean
}) {
  return (
    event: KeyboardEvent<HTMLInputElement> & {
      preventBaseUIHandler?: () => void
    },
  ) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) {
      event.preventBaseUIHandler?.()
      event.stopPropagation()
      return
    }
    const take = () => {
      event.preventDefault()
      event.stopPropagation()
    }
    const plain = !event.altKey && !event.ctrlKey && !event.metaKey
    const toRail =
      (event.key === 'ArrowLeft' &&
        !event.shiftKey &&
        input.query.length === 0) ||
      (event.key === 'Tab' && event.shiftKey)
    if (plain && toRail && input.onFocusRail(event.key === 'Tab')) {
      take()
      return
    }
    if (event.key === 'Escape') {
      take()
      input.onClose?.()
      return
    }
    const highlighted = input.highlighted.current ?? input.firstMatch
    if (
      input.onFocusEffort &&
      event.key === 'ArrowRight' &&
      plain &&
      !event.shiftKey &&
      event.currentTarget.selectionStart === input.query.length
    ) {
      take()
      // The column shows the selected model's effort, so a highlighted model is picked
      // first; the owning popup then moves focus to that model's levels.
      const model = highlighted ? parseModelPickerModelKey(highlighted) : null
      const pickedNew =
        model !== null &&
        highlighted !== input.activeModelKey &&
        input.onPick(model.slug, model.instanceId)
      if (!pickedNew) input.onFocusEffort()
      return
    }
    if (event.key === 'Enter' && highlighted) {
      event.preventBaseUIHandler?.()
      take()
      input.onActivate(highlighted, event.shiftKey)
      return
    }
    // The palette's key gets through everywhere in the console.
    if (matchesKeybinding('palette.toggle', event.nativeEvent)) return
    event.stopPropagation()
  }
}
