import { observerDisplayName } from '@/components/observer-activity/model'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ObserverIcon } from '@/components/ui/ObserverIcon'
import { useObserversSection } from '@/lib/context-groups'
import type { ObserverFiredData } from '@/types/chat'

/**
 * A run of observer events as an eye and a count, which opens the side
 * panel's section that lists their observers.
 */
export function ObserverRollup({
  noun,
  fires,
  onShow,
}: {
  noun: string
  /** What each event says of its observer, oldest first. */
  fires: readonly (ObserverFiredData | undefined)[]
  onShow?: (section: string) => void
}) {
  const section = useObserversSection(
    // One that does not say what it observed is in no worker's list.
    fires.map((fired) => fired?.function_id ?? ''),
  )
  const label = `${fires.length} observer ${noun}`
  // Which observers the run came from, most recent first: two names, then
  // a count, so a run from several observers says so.
  const names: string[] = []
  for (const fired of [...fires].reverse()) {
    const name =
      fired &&
      observerDisplayName({
        action: fired.action,
        label: fired.label,
        functionId: fired.function_id,
      })
    if (name && !names.includes(name)) names.push(name)
  }
  const sources =
    names.length > 2
      ? `${names.slice(0, 2).join(', ')} +${names.length - 2}`
      : names.join(', ')
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            type="button"
            variant="quiet"
            onClick={() => onShow?.(section.id)}
            aria-label={`${label}${sources ? ` from ${sources}` : ''} · show in ${section.label}`}
            className="-ml-3 max-w-full"
          >
            <span className="flex shrink-0 text-warn">
              <ObserverIcon size={16} aria-hidden />
            </span>
            <span className="font-medium text-ink tabular-nums">
              {fires.length}
            </span>
            <span>{noun}</span>
            {sources ? (
              <span className="min-w-0 truncate" data-observer-sources="">
                · {sources}
              </span>
            ) : null}
          </Button>
        }
      />
      <TooltipContent side="bottom">Show in {section.label}</TooltipContent>
    </Tooltip>
  )
}
