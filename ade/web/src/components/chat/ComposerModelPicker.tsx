import { LockedModelLabel } from '@/components/ui/LockedModelLabel'
import type { HarnessCapabilities } from '@/lib/harnesses'
import type { ComposerModelsHost } from './composer/host'
import { ModelPicker } from './ModelPicker'

interface ComposerModelPickerProps
  extends Omit<ComposerModelsHost, 'harnessPicker'> {
  /** What the conversation's harness takes: no `model`, no picker. */
  capabilities: HarnessCapabilities
  disabled?: boolean
  /** Which of the composer's two toolbars it sits in (CSS hides one). */
  layout: 'narrow' | 'wide'
}

/** The composer's model slot: the picker, a side chat's locked label, or nothing. */
export function ComposerModelPicker({
  selected,
  options,
  loading,
  providers,
  openRequest,
  locked,
  fixed,
  onSelect,
  thinkingLevel,
  onThinkingLevelChange,
  speed,
  onSpeedChange,
  capabilities,
  disabled,
  layout,
}: ComposerModelPickerProps) {
  if (!capabilities.model) return null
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
      openRequest={openRequest}
      thinkingLevel={thinkingLevel}
      onChange={onSelect}
      onThinkingLevelChange={onThinkingLevelChange}
      speed={speed}
      onSpeedChange={onSpeedChange}
      disabled={disabled || locked}
      loading={loading}
      showRefresh={false}
      showReasoningEffort={capabilities.effort}
      providers={providers}
      showProviderConfiguration={providers === undefined}
      triggerAppearance="subtle"
      className={
        narrow
          ? 'composer-mobile-model min-w-0 shrink'
          : 'composer-model min-w-0 max-w-[20rem]'
      }
    />
  )
}
