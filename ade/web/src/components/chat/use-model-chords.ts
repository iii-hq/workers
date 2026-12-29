import { type RefObject, useEffect, useRef } from 'react'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import { DEFAULT_SPEED } from '@/types/chat'
import type { ComposerModelsHost } from './composer/host'
import { nextEffort, toggledFast } from './model-picker/lib/iii-models'
import { CYCLE_EFFORT_BINDING, TOGGLE_FAST_BINDING } from './speed'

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
    | 'modelOptions'
    | 'onModelOptionsChange'
  >,
  { enabled, effort }: { enabled: boolean; effort: boolean },
): void {
  const option = models.options.find((entry) => entry.id === models.selected)
  const run = {
    effort: () => {
      if (!enabled || !effort) return
      const next = nextEffort(option, models.thinkingLevel)
      if (next) models.onThinkingLevelChange(next)
    },
    // True when it did: only then does the chord claim the key.
    fast: (): boolean => {
      if (!enabled) return false
      const next = toggledFast(option, {
        speed: models.speed ?? DEFAULT_SPEED,
        modelOptions: models.modelOptions,
      })
      if (!next) return false
      if ('speed' in next) {
        if (!models.onSpeedChange) return false
        models.onSpeedChange(next.speed)
      } else {
        if (!models.onModelOptionsChange) return false
        models.onModelOptionsChange(next.modelOptions)
      }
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
