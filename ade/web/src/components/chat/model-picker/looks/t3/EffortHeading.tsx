/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
/** Matches the search row's box, so one rule runs across the top of the popup. */
export function EffortHeading(props: {
  label: string
  modelLabel: string | null
}) {
  return (
    <div className="shrink-0 px-3 pt-2.5">
      <div className="flex h-8.25 -translate-y-px items-center gap-2 border-b border-border/70 pb-1.5 text-sm">
        <span
          dir="auto"
          className="max-w-2/3 shrink-0 truncate text-muted-foreground"
        >
          {props.label}
        </span>
        {props.modelLabel === null ? null : (
          <span className="ms-auto min-w-0 truncate text-muted-foreground">
            {props.modelLabel}
          </span>
        )}
      </div>
    </div>
  )
}
