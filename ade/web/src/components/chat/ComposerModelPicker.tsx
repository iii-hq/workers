import { LockedModelLabel } from '@/components/ui/LockedModelLabel'
import type { HarnessCapabilities } from '@/lib/harnesses'
import type { DraftPrompt } from '@/lib/prompt-words'
import type { ComposerModelsHost } from './composer/host'
import { ModelPicker } from './ModelPicker'

interface ComposerModelPickerProps extends ComposerModelsHost {
  /** The conversation's harness; absent while there is no harness catalogue. */
  harness?: string
  /** The draft the model is picked for. */
  prompt: DraftPrompt
  /** What the conversation's harness takes. */
  capabilities: HarnessCapabilities
  disabled?: boolean
  /** Why nothing can be changed for the moment: a turn runs. */
  pausedReason?: string | null
  /** Which of the composer's two toolbars it sits in (CSS hides one). */
  layout: 'narrow' | 'wide'
}

/** The composer's model slot: the picker, a side chat's locked label, or nothing. */
export function ComposerModelPicker({
  selected,
  options,
  harness,
  loading,
  providers,
  openRequest,
  openQuery,
  locked,
  fixed,
  onSelect,
  thinkingLevel,
  onThinkingLevelChange,
  speed,
  onSpeedChange,
  modelOptions,
  onModelOptionsChange,
  prompt,
  optionsError,
  harnesses,
  lockedReason,
  switching,
  pausedReason,
  capabilities,
  disabled,
  layout,
}: ComposerModelPickerProps) {
  // Without a model to pick, the harness is still a choice.
  if (!capabilities.model && !harnesses) return null
  const narrow = layout === 'narrow'
  if (fixed) {
    const label = (
      <LockedModelLabel
        label={fixed.label}
        hint={fixed.hint}
        className={narrow ? 'min-w-0' : 'max-w-[20rem]'}
      />
    )
    // The narrowest panes shed it like the picker (the
    // `composer-mobile-model` rule).
    return narrow ? (
      <span className="composer-mobile-model flex min-w-0 shrink">{label}</span>
    ) : (
      label
    )
  }
  return (
    <ModelPicker
      value={selected}
      options={options}
      harness={harness}
      choice={harnesses}
      lockedReason={lockedReason}
      switching={switching}
      pausedReason={pausedReason}
      openRequest={openRequest}
      openQuery={openQuery}
      thinkingLevel={thinkingLevel}
      onChange={onSelect}
      onThinkingLevelChange={onThinkingLevelChange}
      speed={speed}
      onSpeedChange={onSpeedChange}
      modelOptions={modelOptions}
      onModelOptionsChange={onModelOptionsChange}
      prompt={prompt}
      optionsError={optionsError}
      disabled={disabled || locked}
      loading={loading}
      showRefresh={false}
      takesEffort={capabilities.effort}
      providers={providers}
      showProviderConfiguration={providers === undefined}
      triggerAppearance="subtle"
      className={
        narrow
          ? 'composer-mobile-model min-w-0 shrink'
          : 'min-w-0 max-w-[20rem]'
      }
    />
  )
}
