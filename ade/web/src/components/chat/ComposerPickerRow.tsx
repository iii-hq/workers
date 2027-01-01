import { createContext, type ReactNode, useContext } from 'react'

/**
 * True inside the phone's settings sheet: a worker's control beside the model
 * is a row with its name there, and a bare pill on the composer's own row.
 */
export const ComposerPickerListContext = createContext(false)

export function ComposerPickerRow({
  label,
  children,
}: {
  label?: string
  children: ReactNode
}) {
  const listed = useContext(ComposerPickerListContext)
  if (!listed) return <>{children}</>
  return <PickerRow label={label}>{children}</PickerRow>
}

/** A picker that opens its own list, as a row of the settings sheet. */
export function PickerRow({
  icon,
  label,
  children,
}: {
  icon?: ReactNode
  label?: string
  children: ReactNode
}) {
  return (
    // A control that renders null leaves its display:contents wrapper empty: no row.
    <div className="flex min-h-13 min-w-0 items-center gap-3.5 pr-2 pl-4 font-inter text-base has-[>[data-iii-ui]:empty]:hidden pointer-coarse:[&_button]:min-h-control-touch">
      {label ? (
        <>
          {/* Empty for a worker's control: its icon is beside its value. */}
          <span className="size-5 shrink-0 text-ink-faint">{icon}</span>
          <span className="min-w-0 flex-1 font-medium text-ink">{label}</span>
        </>
      ) : null}
      {children}
    </div>
  )
}
