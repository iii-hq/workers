import type { ReactNode, Ref, SVGProps } from 'react'

/**
 * Props every icon takes. The names match lucide-react's so a call site
 * moves by changing its import only: `size` (default 24, the viewBox),
 * `color` (default `currentColor`), and `strokeWidth` /
 * `absoluteStrokeWidth`, which a filled icon accepts and ignores. Size an
 * icon from its className (`size-4`) the way the console always has; colour
 * it with a text colour (`text-ink-faint`), since a filled icon paints with
 * `fill: currentColor`, not a stroke.
 */
export interface IconProps extends Omit<SVGProps<SVGSVGElement>, 'ref'> {
  size?: number | string
  color?: string
  strokeWidth?: number | string
  absoluteStrokeWidth?: boolean
  ref?: Ref<SVGSVGElement>
}

/** Any icon in the set; the type a prop takes when it accepts "an icon". */
export type IconComponent = ((props: IconProps) => ReactNode) & {
  displayName?: string
}

/** lucide-react's name for the same thing, so typed props move unchanged. */
export type LucideIcon = IconComponent
export type LucideProps = IconProps

/**
 * Wraps one icon's shapes in the shared 24×24 frame. Decorative by default
 * (`aria-hidden`); pass `aria-label` (or `role="img"` + a title) to name it.
 */
export function createIcon(
  name: string,
  file: string,
  shapes: ReactNode,
): IconComponent {
  function Icon({
    size = 24,
    color = 'currentColor',
    strokeWidth: _strokeWidth,
    absoluteStrokeWidth: _absoluteStrokeWidth,
    className,
    children,
    ...rest
  }: IconProps) {
    const named = rest['aria-label'] != null || rest['aria-labelledby'] != null
    return (
      <svg
        xmlns="http://www.w3.org/2000/svg"
        viewBox="0 0 24 24"
        width={size}
        height={size}
        // Iconly Bold shapes fill in the icon's colour; the outline UI
        // glyphs (plus, X, search, arrows) set fill="none" on themselves.
        fill={color}
        aria-hidden={named ? undefined : true}
        focusable="false"
        data-iii-icon={file}
        className={className ? `iii-icon ${className}` : 'iii-icon'}
        {...rest}
      >
        {shapes}
        {children}
      </svg>
    )
  }
  Icon.displayName = name
  return Icon
}
