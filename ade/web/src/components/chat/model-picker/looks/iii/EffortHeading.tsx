import { PickerHeading } from './PickerHeading'

// viewport: phone chrome — the max-sm utility here is the console's
// phone-vs-desktop presentation (stacked columns), not pane layout; see
// viewport-breakpoint-conformance.test.ts.

export function EffortHeading(props: {
  label: string
  modelLabel: string | null
}) {
  return (
    <PickerHeading className="max-sm:ml-36">
      <span dir="auto" className="shrink-0 truncate">
        {props.label}
      </span>
      {/* Where the line leads here, it says of which model. */}
      {props.modelLabel === null ? null : (
        <span
          data-effort-of
          className="min-w-0 truncate in-data-line-whole:sr-only"
        >
          of {props.modelLabel}
        </span>
      )}
    </PickerHeading>
  )
}
