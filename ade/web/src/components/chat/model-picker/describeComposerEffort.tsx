/**
 * The chosen options behind the model's name on the trigger.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Workflow as WorkflowIcon } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { levelNote } from '@/lib/level-notes'
import { cn } from '@/lib/utils'
import { ModelMark } from '../ModelMark'
import { providerForModel } from '../model-picker-presentation'
import type { ComposerControlSize } from './ComposerControl'
import { EffortGlyph, FastBolt, resolveEffortGlyph } from './EffortGlyph'
import { columnControls } from './effort-controls'
import { getProviderOptionCurrentLabel } from './lib/model-options'
import {
  buildTraitsTriggerDisplay,
  getDescriptorStringValue,
} from './lib/model-traits'
import { getTraitsSectionVisibility, type TraitsSelectionInput } from './traits'

/** The effort on the trigger as a word, or as bars. */
export type EffortDisplay = 'label' | 'bars'

/**
 * What the model trigger shows after the model name: the effort word (or bars, per the
 * Appearance setting), a bolt for Fast, a workflow icon for Ultracode, and other traits such as a
 * context window.
 */
export function describeComposerEffort(
  traits: TraitsSelectionInput | null,
  effortDisplay: EffortDisplay,
  size: ComposerControlSize,
): { suffix: ReactNode; detail: string | null } {
  if (!traits) return { suffix: null, detail: null }
  const visibility = getTraitsSectionVisibility(traits)
  if (!visibility.hasAnyControls) return { suffix: null, detail: null }
  const modelSelection =
    traits.instanceId && traits.model
      ? {
          instanceId: traits.instanceId,
          model: traits.model,
          options: traits.modelOptions ?? [],
        }
      : null
  const primary = visibility.primarySelectDescriptor
  const display = buildTraitsTriggerDisplay({
    descriptors: visibility.descriptors,
    primarySelectDescriptorId: primary?.id ?? null,
    ultrathinkPromptControlled: visibility.ultrathinkPromptControlled,
    modelSelection,
    reportedModelSelection: traits.reportedModelSelection,
  })
  // The same reasoning control the column lists, wherever the agent put it among its options.
  const reasoning =
    columnControls(visibility.selectDescriptors, visibility.booleanDescriptors)
      .effort?.descriptor ?? null
  const ultrathink =
    visibility.ultrathinkPromptControlled && reasoning === primary
  const level =
    reasoning?.type === 'select'
      ? getDescriptorStringValue(
          reasoning,
          modelSelection,
          traits.reportedModelSelection,
        )
      : null
  const glyph =
    reasoning?.type === 'select'
      ? resolveEffortGlyph(reasoning, ultrathink ? 'ultrathink' : level)
      : null
  // Workflow levels such as Ultracode always show their name; the setting names every level.
  const word = glyph
    ? (glyph.special ?? (effortDisplay === 'label' ? glyph.label : null))
    : !reasoning
      ? null
      : reasoning.type === 'boolean'
        ? reasoning.currentValue === true
          ? `${reasoning.label} On`
          : `${reasoning.label} Off`
        : ultrathink
          ? 'Ultrathink'
          : (getProviderOptionCurrentLabel(
              reasoning,
              modelSelection,
              traits.reportedModelSelection,
            ) ?? (reasoning.id === 'thinking' ? reasoning.label : null))
  // Agent options such as modes live in the picker; the trigger adds only the context window.
  const contextWindow =
    visibility.contextWindowDescriptor &&
    getProviderOptionCurrentLabel(
      visibility.contextWindowDescriptor,
      modelSelection,
      traits.reportedModelSelection,
    )
  if (
    !word &&
    !glyph &&
    !display.speedIcon &&
    !display.ultracode &&
    !contextWindow
  )
    return { suffix: null, detail: display.label }
  // A level that changes what the chat does stays on a narrow button.
  const stays = levelNote(level ?? '') !== undefined
  return {
    detail: display.label,
    suffix: (
      <span
        className={cn(
          // The class a narrow composer hides it by, before it cuts the name.
          !stays && 'composer-model-effort',
          'flex shrink-0 items-center gap-1.5 text-muted-foreground group-hover/model-trigger:text-foreground group-data-pressed/model-trigger:text-foreground group-data-popup-open/model-trigger:text-foreground',
          // A word space after the model name: the regular trigger's gap is wider than one.
          size === 'sm' && '-ms-0.5',
        )}
      >
        {stays ? (
          // Stands in for the name where only a few letters of it would fit.
          <span data-model-picker-name-logo className="hidden">
            <ModelMark
              modelId={traits.model}
              providerId={providerForModel(traits.model ?? '')}
              providerLabel={
                traits.models.find(({ slug }) => slug === traits.model)?.name ??
                traits.model ??
                ''
              }
            />
          </span>
        ) : null}
        {word ? (
          <span data-composer-control-label className="max-w-24 truncate">
            {word}
          </span>
        ) : glyph ? (
          <EffortGlyph count={glyph.count} filled={glyph.filled} size={size} />
        ) : null}
        {display.speedIcon ? (
          <FastBolt ultra={display.speedIcon === 'ultrafast'} />
        ) : null}
        {display.ultracode ? (
          <WorkflowIcon
            aria-hidden="true"
            data-composer-control-icon
            className="size-3"
          />
        ) : null}
        {contextWindow ? (
          <span
            // A label, so icon-only footers drop it; compacted rows drop it before the model.
            data-composer-control-label
            data-composer-secondary-trait
            className="max-w-24 truncate text-xs"
          >
            {contextWindow}
          </span>
        ) : null}
      </span>
    ),
  }
}
