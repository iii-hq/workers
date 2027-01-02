import { BrandLogo } from '@/components/ui/BrandLogo'
import { providerLogo } from '@/lib/logos'

/**
 * A model service's logo, beside its name. The console's own set by the
 * provider's id, installed or not; else the SVG its worker declared
 * (`icon_svg`); else its initial.
 */
export function ProviderIcon({
  iconSvg,
  label,
  providerId,
  className,
}: {
  /** The SVG the provider's worker declared, for one this console doesn't know. */
  iconSvg?: string | null
  /** Provider display name, for the fallback initial. */
  label: string
  providerId?: string | null
  /** Size classes; defaults to the shared 16px icon baseline. */
  className?: string
}) {
  return (
    <BrandLogo
      found={providerLogo(providerId, iconSvg)}
      label={label}
      className={className}
    />
  )
}
