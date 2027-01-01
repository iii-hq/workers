import {
  Activity,
  Check,
  CircleAlert,
  CircleStop,
  Eye,
  LoaderCircle,
  Square,
  SquareTerminal,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import {
  conversationHarnessId,
  DEFAULT_HARNESS_ID,
  harnessEntry,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { formatElapsed } from '@/lib/relative-time'
import { observerDisplayName } from '../../observer-activity/model'
import type {
  ActiveSubagentChipModel,
  SubagentViewModel,
  SubagentVisualStatus,
} from '../active-subagents'
import { HarnessMark } from '../HarnessMark'
import { SUBAGENT_ICON_COMPONENTS } from '../subagent-icons'
import {
  type BackgroundItem,
  endedLine,
  formatClock,
  isLive,
  itemName,
  itemTitle,
  itemTone,
  liveLine,
  oldestLiveStart,
  traySummary,
} from './background-items'
import { WorkGroup, WorkRow, WorkTrayRow } from './WorkTray'

/** An observer that still listens, and when it last saw something here. */
export interface WatchingObserver {
  observer: SessionObserverInfo
  lastEventAt?: number
}

export interface RunningNowProps {
  /** The sub-agents at work, and the ones that failed or were stopped. */
  agents?: Pick<ActiveSubagentChipModel, 'active' | 'ended' | 'truncated'>
  /** What runs, and what ended in the last minute, oldest first. */
  items: readonly BackgroundItem[]
  observers?: readonly WatchingObserver[]
  /** The worker's clock. */
  now: number
  onOpenAgent?: (sessionId: string) => void
  /** Opens an item's output or feed. */
  onOpen: (id: string) => void
  onStop: (id: string) => void
  stopError: (id: string) => string | undefined
  onOpenObserver?: (id: string) => void
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
}

const NO_AGENTS: NonNullable<RunningNowProps['agents']> = {
  active: [],
  ended: [],
  truncated: false,
}

const plural = (count: number, word: string) =>
  `${count} ${word}${count === 1 ? '' : 's'}`

/** Whether the row has something to say. */
export function somethingRuns({
  agents = NO_AGENTS,
  items,
  observers = [],
}: Pick<RunningNowProps, 'agents' | 'items' | 'observers'>): boolean {
  return (
    agents.active.length > 0 ||
    agents.ended.length > 0 ||
    observers.length > 0 ||
    items.some(isLive)
  )
}

/**
 * Everything the conversation has going, in one row over the composer: its
 * sub-agents, its shells and monitors, what it watches for. It opens the
 * list, where each can be opened, and the ones the console can stop have
 * their stop.
 */
export function RunningNow({
  agents = NO_AGENTS,
  items,
  observers = [],
  now,
  defaultOpen,
  onOpenChange,
  ...list
}: RunningNowProps) {
  const live = items.filter(isLive)
  const shells = live.filter((item) => item.kind === 'shell').length
  const monitors = live.length - shells
  const active = agents.active.length
  const failed = agents.ended.filter((a) => a.status === 'failed').length
  const lastEvent = Math.max(
    0,
    ...observers.map((watching) => watching.lastEventAt ?? 0),
  )
  const clock = useRelativeClock(lastEvent || null)
  const lastAge = lastEvent ? formatElapsed(lastEvent, clock) : null
  const oldest = oldestLiveStart(items)

  // The first of these names the row; the others are counted at its right.
  const counts = {
    failed: failed > 0 && active > 0,
    shells: shells > 0,
    monitors: monitors > 0,
    observers: observers.length > 0,
  }
  let icon: ReactNode
  let words: string
  let time: string | null = null
  if (active > 0) {
    icon = <AgentMarks agents={agents.active} />
    words = plural(active, 'agent')
  } else if (observers.length > 0) {
    icon = <Eye className="size-4" />
    words = `Watching ${observers.length}`
    time = lastAge && (lastAge === 'just now' ? lastAge : `${lastAge} ago`)
    counts.observers = false
    counts.failed = failed > 0
  } else if (live.length > 0) {
    icon =
      shells > 0 ? (
        <SquareTerminal className="size-4" />
      ) : (
        <Activity className="size-4" />
      )
    words = traySummary(items)
    time = oldest === undefined ? null : formatClock(now - oldest)
    counts.shells = false
    counts.monitors = false
    counts.failed = failed > 0
  } else if (agents.ended.length > 0) {
    const stopped = agents.ended.length - failed
    icon =
      failed > 0 ? (
        <CircleAlert className="size-4 text-alert" />
      ) : (
        <CircleStop className="size-4" />
      )
    words =
      failed > 0
        ? `${plural(failed, 'agent')} ${failed === 1 ? 'needs' : 'need'} attention`
        : `${plural(stopped, 'agent')} stopped`
  } else {
    icon = <Check className="size-4" />
    words = 'Nothing running now'
  }
  const said = [
    active > 0 && plural(active, 'agent'),
    failed > 0 && `${failed} ${failed === 1 ? 'needs' : 'need'} attention`,
    shells > 0 && plural(shells, 'shell'),
    monitors > 0 && plural(monitors, 'monitor'),
    observers.length > 0 && plural(observers.length, 'observer'),
  ].filter(Boolean)

  return (
    <WorkTrayRow
      data-background-tray=""
      icon={icon}
      label={`Running now: ${said.length > 0 ? said.join(', ') : words.toLowerCase()}. Show them`}
      title="Running now"
      defaultOpen={defaultOpen}
      onOpenChange={onOpenChange}
      trailing={
        <span
          aria-hidden
          className="flex shrink-0 items-center gap-2.5 font-geist-mono text-body text-ink-faint tabular-nums"
        >
          {time ? <span>{time}</span> : null}
          {counts.failed ? (
            <Count icon={<CircleAlert className="size-4 text-alert" />}>
              {failed}
            </Count>
          ) : null}
          {counts.shells ? (
            <Count icon={<SquareTerminal className="size-4" />}>{shells}</Count>
          ) : null}
          {counts.monitors ? (
            <Count icon={<Activity className="size-4" />}>{monitors}</Count>
          ) : null}
          {counts.observers ? (
            <Count icon={<Eye className="size-4" />}>{observers.length}</Count>
          ) : null}
          {/* Four counts take its place on a phone. */}
          {(active > 0 || live.length > 0) &&
          Object.values(counts).some((shown) => !shown) ? (
            <LoaderCircle className="size-4 animate-spin motion-reduce:animate-none" />
          ) : null}
        </span>
      }
      list={(close) => (
        <RunningList
          agents={agents}
          items={items}
          observers={observers}
          now={now}
          {...list}
          onOpen={(id) => {
            close()
            list.onOpen(id)
          }}
          onOpenAgent={(id) => {
            close()
            list.onOpenAgent?.(id)
          }}
          onOpenObserver={(id) => {
            close()
            list.onOpenObserver?.(id)
          }}
        />
      )}
    >
      {words}
    </WorkTrayRow>
  )
}

function Count({ icon, children }: { icon: ReactNode; children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1">
      {icon}
      {children}
    </span>
  )
}

/** An agent's face: its own, or the harness it runs on. */
function AgentMark({
  agent,
  className,
}: {
  agent: SubagentViewModel
  className: string
}) {
  const harnessId = conversationHarnessId(agent.conversation)
  const catalog = useHarnessCatalog(harnessId !== DEFAULT_HARNESS_ID)
  const Icon = SUBAGENT_ICON_COMPONENTS[agent.appearance.icon]
  return agent.appearance.icon === 'agent' ? (
    <HarnessMark
      harness={harnessEntry(catalog, harnessId)}
      className={className}
    />
  ) : (
    <span className="chat-agent-row__mark" data-color={agent.appearance.color}>
      <Icon aria-hidden className={className} />
    </span>
  )
}

/** The first three of them, one over the other. */
function AgentMarks({ agents }: { agents: readonly SubagentViewModel[] }) {
  return (
    <span className="flex -space-x-1.5">
      {agents.slice(0, 3).map((agent) => (
        <span
          key={agent.sessionId}
          className="grid size-5.5 place-items-center rounded-full border border-edge bg-card"
        >
          <AgentMark agent={agent} className="size-4" />
        </span>
      ))}
    </span>
  )
}

const AGENT_WORDS: Record<SubagentVisualStatus, string> = {
  queued: 'Queued',
  working: 'Working',
  waiting: 'Waiting',
  disconnected: 'Disconnected',
  completed: 'Ended',
  failed: 'Needs attention',
  stopped: 'Stopped',
}

/** What is at work, each kind under its name. */
export function RunningList({
  agents = NO_AGENTS,
  items,
  observers = [],
  now,
  onOpenAgent,
  onOpen,
  onStop,
  stopError,
  onOpenObserver,
}: Omit<RunningNowProps, 'defaultOpen' | 'onOpenChange'>) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const everyAgent: SubagentViewModel[] = [...agents.active, ...agents.ended]
  const live = items.filter(isLive)
  const ended = items.filter((item) => !isLive(item))
  const row = (item: BackgroundItem) => (
    <BackgroundRow
      key={item.id}
      item={item}
      now={now}
      onOpen={onOpen}
      onStop={onStop}
      stopError={stopError(item.id)}
    />
  )
  const group = (name: string, rows: readonly ReactNode[]) =>
    rows.length > 0 ? (
      <WorkGroup key={name} name={name} count={rows.length}>
        {rows}
      </WorkGroup>
    ) : null
  const working = group(
    'Agents',
    everyAgent.map((agent) => (
      <AgentRow
        key={agent.sessionId}
        agent={agent}
        onOpen={() => onOpenAgent?.(agent.sessionId)}
      />
    )),
  )
  const more = agents.truncated ? (
    <p key="truncated" className="text-body text-ink-faint">
      There are more than this list reads.
    </p>
  ) : null
  const watched = group(
    'Observers',
    observers.map((watching) => (
      <ObserverRow
        key={watching.observer.id}
        watching={watching}
        onOpen={() => onOpenObserver?.(watching.observer.id)}
      />
    )),
  )
  const shells = group(
    'Shells',
    live.filter((item) => item.kind === 'shell').map(row),
  )
  const monitors = group(
    'Monitors',
    live.filter((item) => item.kind === 'monitor').map(row),
  )
  const finished = group('Just finished', ended.map(row))
  // Beside each other where there is room; on a phone one list, with what
  // can be stopped before what only watches.
  const columns = (
    phone
      ? [[working, more, shells, monitors, watched, finished]]
      : [
          [working, more, watched],
          [shells, monitors, finished],
        ]
  )
    .map((column) => column.filter(Boolean))
    .filter((column) => column.length > 0)
  return (
    <div
      className={
        columns.length > 1 ? 'grid @xl:grid-cols-2 @xl:gap-x-8' : undefined
      }
      data-background-list=""
    >
      {columns.length === 0 ? (
        <p className="py-3 text-sm text-ink-faint">Nothing running now.</p>
      ) : null}
      {columns.map((column, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: at most two columns, in a fixed order.
        <div key={index} className="min-w-0">
          {column}
        </div>
      ))}
    </div>
  )
}

function AgentRow({
  agent,
  onOpen,
}: {
  agent: SubagentViewModel
  onOpen: () => void
}) {
  const { createdAt } = agent.conversation
  const now = useRelativeClock(createdAt)
  const words = AGENT_WORDS[agent.status]
  const age = formatElapsed(createdAt, now)
  return (
    <WorkRow
      data-session-id={agent.sessionId}
      data-status={agent.status}
      mark={<AgentMark agent={agent} className="size-4.5" />}
      title={agent.appearance.name}
      line={
        age
          ? `${words} · sent ${age === 'just now' ? age : `${age} ago`}`
          : words
      }
      alert={agent.status === 'failed'}
      label={`Open ${agent.appearance.name} sub-agent in a new panel (${words.toLowerCase()})`}
      onOpen={onOpen}
    />
  )
}

function ObserverRow({
  watching: { observer, lastEventAt },
  onOpen,
}: {
  watching: WatchingObserver
  onOpen: () => void
}) {
  const now = useRelativeClock(lastEventAt)
  const name = observerDisplayName(observer)
  const age = formatElapsed(lastEventAt, now)
  const fires = observer.fires ?? 0
  return (
    <WorkRow
      data-observer-id={observer.id}
      mark={<Eye className="size-4" />}
      title={name}
      line={`Watching · ${
        age
          ? `last event ${age === 'just now' ? age : `${age} ago`}`
          : fires > 0
            ? plural(fires, 'event')
            : 'no events yet'
      }`}
      label={`${name}, watching: show its details`}
      onOpen={onOpen}
    />
  )
}

function BackgroundRow({
  item,
  now,
  onOpen,
  onStop,
  stopError,
}: {
  item: BackgroundItem
  now: number
  onOpen: (id: string) => void
  onStop: (id: string) => void
  stopError?: string
}) {
  const title = itemTitle(item)
  const live = isLive(item)
  const stopping = item.state === 'stopping'
  const wrong = itemTone(item) === 'alert'
  return (
    <WorkRow
      data-background-row={item.id}
      data-state={item.state}
      mark={
        wrong ? (
          <CircleAlert className="size-4 text-alert" />
        ) : item.kind === 'monitor' ? (
          <Activity className="size-4" />
        ) : (
          <SquareTerminal className="size-4" />
        )
      }
      title={title}
      line={live ? liveLine(item, now) : endedLine(item, now)}
      mono={live}
      alert={wrong}
      label={`${title}, ${itemName(item)}: show its ${item.kind === 'monitor' ? 'events' : 'output'}`}
      onOpen={() => onOpen(item.id)}
      error={stopError ? `Couldn't stop it: ${stopError}` : undefined}
      action={
        live ? (
          // One button in both states, so focus stays on it while it stops.
          <IconButton
            label={
              stopping ? `Stopping ${itemName(item)}` : `Stop ${itemName(item)}`
            }
            size="lg"
            className="-mr-2.5 pointer-coarse:size-control-touch"
            data-background-stop={item.id}
            data-background-stopping={stopping ? '' : undefined}
            aria-disabled={stopping || undefined}
            aria-busy={stopping || undefined}
            onClick={stopping ? undefined : () => onStop(item.id)}
          >
            {stopping ? (
              <LoaderCircle
                aria-hidden
                className="size-4 animate-spin motion-reduce:animate-none"
              />
            ) : (
              <Square aria-hidden className="size-4 fill-current" />
            )}
          </IconButton>
        ) : undefined
      }
    />
  )
}
