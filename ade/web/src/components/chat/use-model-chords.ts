import { type RefObject, useEffect, useRef } from 'react'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import type { ComposerModelsHost } from './composer/host'
import { effortOptionsFor } from './ModelPicker'
import { CYCLE_EFFORT_BINDING } from './PinnedModelMenu'
import { TOGGLE_FAST_BINDING, toggledSpeed } from './SpeedControl'

/**
 * ⌘⇧/ steps the effort to the next level the model offers, wrapping, and ⌘⇧E
 * flips Fast. Both reach the whole chat pane, not just the editor; a composer
 * outside a workspace pane keeps to its own card. The model menu renders
 * outside the pane and answers ⌘⇧E itself.
 */
export function useModelChords(
  shellRef: RefObject<HTMLElement | null>,
  models: Pick<
    ComposerModelsHost,
    | 'selected'
    | 'options'
    | 'thinkingLevel'
    | 'onThinkingLevelChange'
    | 'speed'
    | 'onSpeedChange'
  >,
  { enabled, effort }: { enabled: boolean; effort: boolean },
): void {
  const option = models.options.find((entry) => entry.id === models.selected)
  const run = {
    effort: () => {
      if (!enabled || !effort) return
      const levels = effortOptionsFor(option).filter((level) => !level.disabled)
      if (levels.length < 2) return
      const at = levels.findIndex(
        (level) => level.effort === models.thinkingLevel,
      )
      const next = levels[(at + 1) % levels.length]
      if (next) models.onThinkingLevelChange(next.effort)
    },
    // True when it did: only then does the chord claim the key.
    fast: (): boolean => {
      if (!enabled || !models.onSpeedChange) return false
      const next = toggledSpeed(option, models.speed)
      if (!next) return false
      models.onSpeedChange(next)
      return true
    },
  }
  const runRef = useRef(run)
  runRef.current = run
  useEffect(() => {
    const node = shellRef.current
    if (!node) return
    const scope =
      node.closest<HTMLElement>(
        '[data-pane-tab-id], [data-workspace-pane-id]',
      ) ?? node
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.target instanceof Node) || !scope.contains(event.target))
        return
      if (bindingMatchesEvent(TOGGLE_FAST_BINDING, event)) {
        if (runRef.current.fast()) event.preventDefault()
        return
      }
      if (!bindingMatchesEvent(CYCLE_EFFORT_BINDING, event)) return
      event.preventDefault()
      runRef.current.effort()
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [shellRef])
}
