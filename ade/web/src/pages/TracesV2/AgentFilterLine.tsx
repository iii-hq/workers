import { Fragment, type ReactNode } from 'react'
import { Button } from '@/components/ui/Button'
import {
  describeTracesFilter,
  opensOnly,
  type TracesFilter,
} from '@/lib/traces-ask'

interface LineProps {
  label: string
  filter: TracesFilter
  children: ReactNode
}

function Line({ label, filter, children }: LineProps) {
  return (
    <div
      role="status"
      className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-border px-3 py-1.5 text-xs"
    >
      {/* Never cut: what isn't read here could be what the filter hides. */}
      <p className="min-w-0 flex-1 basis-48 text-muted-foreground [overflow-wrap:anywhere]">
        <span className="font-medium text-foreground">{label}</span>{' '}
        {describeTracesFilter(filter).map(({ words, text }, index) => (
          <Fragment key={words}>
            {index > 0 ? ', ' : null}
            {words}
            {text ? (
              <>
                {' '}
                <bdi className="inline-block max-w-full overflow-hidden rounded-sm bg-muted px-1 align-bottom text-foreground">
                  “{text}”
                </bdi>
              </>
            ) : null}
          </Fragment>
        ))}
      </p>
      <div className="flex shrink-0 gap-1">{children}</div>
    </div>
  )
}

const labelOf = (on: TracesFilter) => {
  if (Object.keys(on).length === 0) return 'The agent’s filter is off.'
  return opensOnly(on) ? 'Opened by the agent:' : 'Filtered by the agent:'
}

/**
 * Says what an agent has filtered here for as long as any of it is on, and
 * what it would like to. The first can't be closed, only undone: a filter
 * nobody sees hides things.
 */
export function AgentFilterLine({
  on,
  offer,
  onShow,
  onBack,
  onDecline,
}: {
  on?: TracesFilter
  offer?: TracesFilter
  onShow: () => void
  onBack: () => void
  onDecline: () => void
}) {
  return (
    <>
      {on ? (
        <Line label={labelOf(on)} filter={on}>
          <Button variant="ghost" size="sm" onClick={onBack}>
            Back to yours
          </Button>
        </Line>
      ) : null}
      {offer ? (
        <Line label="The agent has a filter for you:" filter={offer}>
          <Button variant="ghost" size="sm" onClick={onShow}>
            Show
          </Button>
          <Button variant="ghost" size="sm" onClick={onDecline}>
            No, thanks
          </Button>
        </Line>
      ) : null}
    </>
  )
}
