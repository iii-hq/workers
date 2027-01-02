import { type CSSProperties, useId } from 'react'
import type { FoundLogo } from '@/lib/logos'
import { providerIconMaskUrl, providerInitial } from '@/lib/provider-icon'
import { cn } from '@/lib/utils'
import './BrandLogo.css'

/**
 * The one place a harness's or a service's logo is drawn, at the shared 16px
 * icon size and in its own colours for light and dark. Without a logo, the
 * name's initial on a quiet tile. Reached through `HarnessMark`, `ModelMark`
 * and `ProviderIcon`, which say what the logo stands for.
 */
export function BrandLogo({
  found,
  label,
  className,
}: {
  found: FoundLogo | null
  /** The name beside it, for the initial. */
  label: string
  /** Size classes; a logo takes no text colour. */
  className?: string
}) {
  // `url(#…)` wants a plain fragment; React's ids carry punctuation.
  const gradientId = `logo-${useId().replace(/[^\w-]/g, '')}`
  if (!found) {
    return (
      <span
        aria-hidden
        data-logo="initial"
        className={cn(
          'flex size-4 shrink-0 items-center justify-center rounded-xs bg-surface-selected font-sans text-meta font-semibold leading-none text-ink-faint',
          className,
        )}
      >
        {providerInitial(label)}
      </span>
    )
  }
  const { name, logo } = found
  if ('image' in logo) {
    return (
      // Not one of a reply's pictures, which open in the viewer on a click.
      <span
        aria-hidden
        data-logo={name}
        data-image-zoom-exempt=""
        className={cn('inline-block size-4 shrink-0', className)}
      >
        <img
          alt=""
          data-broadcast-safe=""
          src={logo.image}
          className="size-full object-contain"
          draggable={false}
        />
      </span>
    )
  }
  if ('svg' in logo) {
    return (
      <span
        aria-hidden
        data-logo={name}
        className={cn(
          'brand-logo-mask size-4 shrink-0 bg-(--logo-light) dark:bg-(--logo-dark)',
          className,
        )}
        style={
          {
            '--logo-light': logo.fill.light,
            '--logo-dark': logo.fill.dark,
            '--logo-mask': providerIconMaskUrl(logo.svg),
          } as CSSProperties
        }
      />
    )
  }
  return (
    <svg
      viewBox={logo.viewBox}
      aria-hidden="true"
      data-logo={name}
      className={cn(
        'size-4 shrink-0 fill-(--logo-light) dark:fill-(--logo-dark)',
        className,
      )}
      style={
        {
          '--logo-light': logo.fill.light,
          '--logo-dark': logo.fill.dark,
        } as CSSProperties
      }
    >
      {logo.paths.map(({ d, fillRule, fill, gradient }, index) => {
        if (fill) {
          return (
            <path
              key={d}
              d={d}
              fillRule={fillRule}
              className="fill-(--path-light) dark:fill-(--path-dark)"
              style={
                {
                  '--path-light': fill.light,
                  '--path-dark': fill.dark,
                } as CSSProperties
              }
            />
          )
        }
        if (!gradient) return <path key={d} d={d} fillRule={fillRule} />
        const { stops, ...line } = gradient
        const id = `${gradientId}-${index}`
        return (
          <g key={d}>
            <linearGradient id={id} gradientUnits="userSpaceOnUse" {...line}>
              {stops.map((stop) => (
                <stop
                  key={stop.offset}
                  offset={stop.offset}
                  stopColor={stop.color}
                />
              ))}
            </linearGradient>
            <path d={d} fillRule={fillRule} fill={`url(#${id})`} />
          </g>
        )
      })}
    </svg>
  )
}
