import { BrandLogo } from '@/components/ui/BrandLogo'
import { providerLogo } from '@/lib/logos'
import type { ModelId } from '@/types/chat'
import { modelFamily } from './model-picker-presentation'

const FAMILY_PROVIDER = { claude: 'claude-code', gpt: 'openai' } as const

/**
 * A model's logo, beside the model's name or, on a button without room for
 * that, in its place: its serving provider's,
 * so the same model through an API key (Anthropic's) and a subscription
 * (Claude's) reads as two. A bare model id, or a provider without a logo,
 * takes the family's.
 */
export function ModelMark({
  modelId,
  modelLabel,
  providerId,
  providerLabel,
  providerIconSvg,
  className,
}: {
  modelId: ModelId | null | undefined
  /** The model's catalog label, read alongside the id for the family. */
  modelLabel?: string | null
  providerId?: string | null
  providerLabel: string
  /** The SVG the provider's worker declared, for one this console doesn't know. */
  providerIconSvg?: string | null
  /** Size classes; defaults to the shared 16px icon baseline. */
  className?: string
}) {
  const family = modelFamily(modelId, modelLabel)
  return (
    <BrandLogo
      found={
        providerLogo(providerId, providerIconSvg) ??
        (family ? providerLogo(FAMILY_PROVIDER[family]) : null)
      }
      label={providerLabel}
      className={className}
    />
  )
}
