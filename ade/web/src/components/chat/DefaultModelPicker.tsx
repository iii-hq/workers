import { useEffect, useMemo, useRef } from 'react'
import { useHarnessModels } from '@/hooks/use-harness-models'
import {
  BUILT_IN_CATALOG,
  type HarnessCatalog,
  harnessPickable,
  harnessStateLabel,
  refreshHarnessCatalog,
} from '@/lib/harnesses'
import { chatFields, type ModelSelection, toSelection } from '@/lib/new-chats'
import { DEFAULT_SPEED } from '@/types/chat'
import { ModelPicker, type ModelPickerProps } from './ModelPicker'
import type { HarnessChoice, ModelPickerAutomatic } from './model-picker/types'

/** Why the saved model can't start a chat now; null when it can. */
export function useSelectionNote(
  selection: ModelSelection | null,
  catalog: HarnessCatalog,
): string | null {
  const read = useMemo(
    () => (selection ? [selection.harness] : []),
    [selection],
  )
  const list = useHarnessModels(read)(selection?.harness ?? '')
  if (!selection) return null
  const entry = catalog.harnesses.find(({ id }) => id === selection.harness)
  if (!entry)
    // Before the engine's list is read there is only iii.
    return catalog === BUILT_IN_CATALOG
      ? null
      : 'This harness is not available on this engine.'
  if (!harnessPickable(entry))
    return `${entry.name}: ${entry.detail || harnessStateLabel(entry, catalog.default)}`
  if (
    list.state === 'ready' &&
    !list.options.some(({ id }) => id === selection.model)
  )
    return `${entry.name} doesn’t offer this model now.`
  return null
}

/**
 * The model picker for a stored model with its options, in any harness: the
 * default for new chats, and a project's own.
 */
export function DefaultModelPicker({
  selection,
  onChange,
  catalog,
  automatic,
  note,
  disabled = false,
  triggerAppearance,
  className,
}: {
  selection: ModelSelection | null
  onChange: (next: ModelSelection) => void
  catalog: HarnessCatalog
  /** What stands there, and in the list, for no model at all. */
  automatic?: ModelPickerAutomatic
  /** Why it can't run (`useSelectionNote`): its options are hidden then. */
  note: string | null
  disabled?: boolean
  triggerAppearance?: ModelPickerProps['triggerAppearance']
  className?: string
}) {
  const harness = selection?.harness ?? catalog.default
  const ids = useMemo(() => [harness], [harness])
  const { options, providers, state } = useHarnessModels(ids)(harness)
  const chosen = chatFields(selection?.options)
  // The picker says a pick in two steps, the model and then its effort; the
  // second must not start from what was selected before the first.
  const picked = useRef<ModelSelection | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new selection is the answer to the pick
  useEffect(() => {
    picked.current = null
  }, [selection])
  const store = (next: ModelSelection) => {
    picked.current = next
    onChange(next)
  }
  const change = (next: Partial<typeof chosen>) => {
    const from = picked.current ?? selection
    const option = options.find(({ id }) => id === from?.model)
    if (option)
      store(
        toSelection(harness, option, { ...chatFields(from?.options), ...next }),
      )
  }
  const choice: HarnessChoice = {
    entries: catalog.harnesses,
    reasonFor: (entry) =>
      !harnessPickable(entry)
        ? entry.detail || harnessStateLabel(entry, catalog.default)
        : entry.capabilities.model
          ? null
          : 'Its model can’t be chosen here',
    note: null,
    onPick: (entry, model, effort) => {
      if (model)
        store({
          harness: entry.id,
          model,
          ...(effort === 'default'
            ? {}
            : { options: [{ id: 'effort', value: effort }] }),
        })
      return { asks: false }
    },
    onOpen: () => void refreshHarnessCatalog(),
  }
  return (
    <ModelPicker
      value={selection?.model ?? null}
      options={options}
      providers={providers}
      loading={state === 'loading'}
      harness={harness}
      choice={choice}
      automatic={automatic}
      thinkingLevel={chosen.thinkingLevel}
      speed={chosen.speed}
      modelOptions={chosen.modelOptions}
      showReasoningEffort={note === null}
      onChange={(model, effort) => {
        const next = options.find(({ id }) => id === model)
        if (!next) return
        store(
          toSelection(harness, next, {
            thinkingLevel: effort ?? 'default',
            // The speed was the other model's.
            speed: DEFAULT_SPEED,
          }),
        )
      }}
      // A model pick brings its effort along (`onChange` above).
      onThinkingLevelChange={(thinkingLevel) => change({ thinkingLevel })}
      onSpeedChange={(speed) => change({ speed })}
      onModelOptionsChange={(modelOptions) => change({ modelOptions })}
      showRefresh={false}
      disabled={disabled}
      triggerAppearance={triggerAppearance}
      className={className}
    />
  )
}
