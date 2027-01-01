// viewport: phone chrome — a menu is a bottom sheet in the phone layout and only
// there needs a title; see viewport-breakpoint-conformance.test.ts.

/**
 * What a menu is about, where it opens as a phone's bottom sheet: there it
 * covers the row it came from. Beside the row, on a desktop, it says nothing
 * the reader isn't looking at, so it isn't there.
 */
export function MenuSheetTitle({
  title,
  description,
}: {
  title: string
  description?: string
}) {
  return (
    <div
      role="presentation"
      className="flex flex-col gap-0.5 px-3 pt-1 pb-2 sm:hidden"
    >
      <span className="truncate text-lg leading-6 font-semibold text-ink">
        {title}
      </span>
      {description ? (
        <span className="truncate text-sm text-ink-faint">{description}</span>
      ) : null}
    </div>
  )
}
