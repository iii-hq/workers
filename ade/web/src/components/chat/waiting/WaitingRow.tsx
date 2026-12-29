import {
  Bot,
  CircleDashed,
  Clock,
  Globe,
  MessageCircleQuestionMark,
  Radar,
  ShieldQuestion,
  Terminal,
  TriangleAlert,
} from '@iii-workers/icons'
import { Fragment, type ReactNode, useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { Pressable } from '@/components/ui/Pressable'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import { cn } from '@/lib/utils'
import { formatClock } from '../background/background-items'
import {
  type BackgroundStore,
  useBackgroundSnapshot,
} from '../background/background-store'
import { useClock } from '../background/use-clock'
import { limitLine } from './limit-line'
import {
  InlineButton,
  ThreadNow,
  type ThreadNowItem,
  useThreadNowDisclosure,
} from './ThreadNow'
import { UserExclamationIcon } from './UserExclamationIcon'
import type { Waiting } from './use-waiting'
import {
  ACTION_REPLY,
  asksItself,
  besideTurn,
  clockTime,
  counted,
  kindWord,
  needingYou,
  ownAction,
  stateWord,
  uncheckedWords,
  type WaitingEntry,
  workLine,
} from './waiting-list'

const ICONS: Record<string, typeof Terminal> = {
  subagent: Bot,
  command: Terminal,
  server: Globe,
  monitor: Radar,
  timer: Clock,
}
const nameOf = (entry: WaitingEntry) => entry.title ?? kindWord(entry.kind)

/** How long something lasts, ticking on the harness's clock. */
function Elapsed({ since, skewMs }: { since: number; skewMs: number }) {
  const now = useClock(true, skewMs)
  return <span className="tabular-nums">{formatClock(now - since)}</span>
}

function EntryIcon({ entry }: { entry: WaitingEntry }) {
  const Icon = ICONS[entry.kind] ?? CircleDashed
  return <Icon aria-hidden className="size-4 shrink-0" />
}

/** Whether the line says all that Details would, and stops what it could. */
const repeats = (entries: readonly WaitingEntry[]) =>
  entries.length === 1 &&
  !entries[0].askFirst &&
  ['timer', 'observer'].includes(entries[0].kind)

function DetailsTrigger({
  hidden = false,
  of,
}: {
  hidden?: boolean
  /** What it shows, where another Details stands beside it. */
  of?: string
}) {
  const { open, setOpen, panelId } = useThreadNowDisclosure()
  return (
    <InlineButton
      aria-expanded={open}
      aria-controls={open ? panelId : undefined}
      aria-label={of && `${open ? 'Hide details' : 'Details'}: ${of}`}
      className={cn(
        hidden && !open && 'hidden group-data-text-cut-off/now:inline-flex',
      )}
      onClick={() => setOpen(!open)}
    >
      {open ? 'Hide' : 'Details'}
    </InlineButton>
  )
}

function TryAgain({ readAgain }: { readAgain: () => Promise<void> }) {
  const [trying, setTrying] = useState(false)
  return (
    <InlineButton
      disabled={trying}
      onClick={async () => {
        setTrying(true)
        await readAgain()
        setTrying(false)
      }}
    >
      {trying ? 'Trying…' : 'Try again'}
    </InlineButton>
  )
}

/** Nobody presses twice before the line has gone. */
const ANSWERED_FOR_MS = 5_000

/** "Done" when the chat didn't notice, "That's yours" when it asks for nothing. */
function AnswerAction({
  what,
  onAnswer,
}: {
  what: string
  onAnswer: (text: string) => void
}) {
  const [answered, setAnswered] = useState(false)
  const answer = (text: string) => {
    setAnswered(true)
    // Still there after that: it was not sent, or the agent said it again.
    setTimeout(() => setAnswered(false), ANSWERED_FOR_MS)
    onAnswer(text)
  }
  return (
    <>
      <InlineButton
        aria-label={`Done: ${what}`}
        disabled={answered}
        onClick={() => answer(ACTION_REPLY.done)}
      >
        Done
      </InlineButton>
      <InlineButton
        aria-label={`That's yours: ${what}`}
        title="Send it back: the agent does it itself, or says why it can't"
        disabled={answered}
        onClick={() => answer(ACTION_REPLY.yours)}
      >
        That's yours
      </InlineButton>
    </>
  )
}

interface DetailsProps {
  entries: readonly WaitingEntry[]
  skewMs: number
  stopping: ReadonlySet<string>
  canStop: boolean
  onOpen: (entry: WaitingEntry) => (() => void) | undefined
  onStop: (entry: WaitingEntry) => void
  /** What its entries are for. */
  label?: string
}

function Details({
  entries,
  skewMs,
  stopping,
  canStop,
  onOpen,
  onStop,
  label = 'What goes on',
}: DetailsProps) {
  const { panelId } = useThreadNowDisclosure()
  return (
    <ul
      id={panelId}
      aria-label={label}
      className="mt-1 max-h-96 overflow-y-auto"
    >
      {entries.map((entry, index) => {
        const open = onOpen(entry)
        const name = nameOf(entry)
        const words = (
          <>
            <EntryIcon entry={entry} />
            {/* In full: this is where a title the line cuts off is read. */}
            <span dir="auto" className="wrap-anywhere min-w-0">
              {name}
            </span>
          </>
        )
        return (
          <li
            key={entry.id}
            data-waiting-entry={entry.id}
            className="relative flex min-h-7 min-w-0 items-center gap-2 ps-6 text-ink-faint text-sm pointer-coarse:min-h-11"
          >
            {/* One group, so the lines never double where they meet. */}
            <span
              aria-hidden
              className="pointer-events-none absolute start-2 -top-px bottom-0 w-3 opacity-45"
            >
              {index === entries.length - 1 ? null : (
                <span className="absolute inset-y-0 start-0 border-current border-s" />
              )}
              <span className="absolute start-0 top-0 h-[calc(50%+1px)] w-full rounded-es-md border-current border-s border-b" />
            </span>
            {open ? (
              <Pressable
                className="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded-xs text-start hover:text-ink"
                onClick={open}
              >
                {words}
              </Pressable>
            ) : (
              <span className="flex min-w-0 flex-1 items-center gap-1.5">
                {words}
              </span>
            )}
            <span
              className={cn('shrink-0', entry.state === 'stuck' && 'text-warn')}
            >
              {stateWord(entry)}
            </span>
            {entry.sinceMs !== undefined ? (
              <Elapsed since={entry.sinceMs} skewMs={skewMs} />
            ) : null}
            {canStop && entry.canStop ? (
              <InlineButton
                aria-label={`${stopping.has(entry.id) ? 'Stopping' : 'Stop'} ${name}`}
                disabled={stopping.has(entry.id)}
                onClick={() => onStop(entry)}
              >
                {stopping.has(entry.id) ? 'Stopping…' : 'Stop'}
              </InlineButton>
            ) : null}
          </li>
        )
      })}
    </ul>
  )
}

export interface WaitingRowProps {
  conversationId: string
  waiting: Waiting
  /** The chat stands at its usage limit. */
  limit: LimitWaitEntry | null
  /** A turn runs. What it started is its own to show, and Stop belongs to it. */
  running: boolean
  readOnly: boolean
  onOpenSession?: (sessionId: string) => void
  /** Sends the chat a message of the person's. */
  onAnswer?: (text: string) => void
  /** The sub-agents whose approval stands as a card in this chat already. */
  approvalsHere?: ReadonlySet<string>
  /** Another harness's commands and their output, where its worker keeps it. */
  background?: BackgroundStore | null
}

/**
 * The end of the chat: the sub-agent that needs the person, a usage limit, and
 * what goes on without them. Nothing while there is nothing, no word like
 * "idle".
 */
export function WaitingRow({
  conversationId,
  waiting,
  limit,
  running,
  readOnly,
  onOpenSession,
  onAnswer,
  approvalsHere,
  background = null,
}: WaitingRowProps) {
  const [asking, setAsking] = useState<WaitingEntry | null>(null)
  const { items } = useBackgroundSnapshot(background)
  const { list, unread, lostCommands, stopping, stopError, stop, readAgain } =
    waiting
  const entries = shownEntries(waiting, running)
  const skewMs = list?.skewMs ?? 0

  const asks = needingYou(entries, conversationId, approvalsHere)
  const open = (entry: WaitingEntry) => {
    const { sessionId } = entry
    if (sessionId && sessionId !== conversationId && onOpenSession)
      return () => onOpenSession(sessionId)
    const id = entry.id.replace(/^command:/, '')
    return background && items.some((item) => item.id === id)
      ? () => background.openView(id)
      : undefined
  }
  const [first] = asks
  const attention: ThreadNowItem | null = first
    ? {
        id: 'needs-you',
        wraps: first.kind === 'action',
        icon:
          first.kind === 'approval' ? (
            <ShieldQuestion className="text-accent-ink" />
          ) : first.kind === 'action' ? (
            <UserExclamationIcon className="text-accent-ink" />
          ) : (
            <MessageCircleQuestionMark className="text-accent-ink" />
          ),
        title:
          asks.length === 1
            ? first.kind === 'approval'
              ? 'A sub-agent needs your approval'
              : first.kind === 'question'
                ? 'A sub-agent asks you'
                : 'A sub-agent needs you'
            : `${asks.length} sub-agents need you`,
        // By the sub-agent's name where the list has it, else by its question.
        description: asks.map((entry, index) => {
          const agent = entries.find(
            (other) =>
              other.kind === 'subagent' && other.sessionId === entry.sessionId,
          )
          const several = asks.length > 1
          const name = (several ? agent?.title : undefined) ?? entry.title
          if (!name) return null
          return (
            <Fragment key={entry.id}>
              {index > 0 ? ', ' : null}
              {several && onOpenSession ? (
                <InlineButton tone="muted" onClick={open(entry)}>
                  {name}
                </InlineButton>
              ) : (
                name
              )}
            </Fragment>
          )
        }),
        actions: onOpenSession ? (
          <InlineButton onClick={open(first)}>
            {first.kind === 'approval'
              ? 'Open approval'
              : first.kind === 'question'
                ? 'Open question'
                : 'Open'}
          </InlineButton>
        ) : undefined,
      }
    : null

  const lines: ThreadNowItem[] = []
  const stopButton = (stoppable: readonly WaitingEntry[]) => {
    if (readOnly || stoppable.length === 0) return null
    const isStopping = stoppable.every(({ id }) => stopping.has(id))
    return (
      <InlineButton
        // It can end several things, and more buttons called Stop stand
        // in Details: its name says what ends.
        aria-label={`${isStopping ? 'Stopping' : 'Stop'} ${
          stoppable.length === 1 ? nameOf(stoppable[0]) : counted(stoppable)
        }`}
        disabled={running || isStopping}
        onClick={() => void stop(stoppable)}
      >
        {isStopping ? 'Stopping…' : 'Stop'}
      </InlineButton>
    )
  }
  /** Why one of `of` couldn't be stopped. A worker can also say so later, in its list. */
  const stopProblem = (of: readonly WaitingEntry[]) => {
    const now = of.find(({ id }) => id === stopError?.id)
    const failed = now ?? of.find((entry) => entry.stopError)
    const why = now ? stopError?.why : failed?.stopError
    return failed && `Couldn't stop ${nameOf(failed)}: ${why}`
  }
  const details = (of: readonly WaitingEntry[], label?: string) => (
    <Details
      entries={of}
      label={label}
      skewMs={skewMs}
      stopping={stopping}
      canStop={!readOnly}
      onOpen={open}
      onStop={(entry) =>
        entry.askFirst ? setAsking(entry) : void stop([entry])
      }
    />
  )
  // Work only the person can finish gets its own line, so it never hides among
  // dev servers and watchers.
  const action = ownAction(entries, conversationId)
  const forPerson = list?.entries.filter((entry) => entry.needsPerson) ?? []
  const canAnswer =
    !readOnly &&
    onAnswer !== undefined &&
    // An open question would take the message for its answer.
    !asksItself(entries, conversationId)
  const actionLine: ThreadNowItem | null = action
    ? {
        id: 'user-action',
        icon: <UserExclamationIcon className="text-accent-ink" />,
        live: true,
        // What they have to do is the point: never cut off.
        wraps: true,
        title: 'Waiting on you',
        description: action.title,
        problem: stopProblem(forPerson),
        clock:
          action.sinceMs !== undefined ? (
            <Elapsed since={action.sinceMs} skewMs={skewMs} />
          ) : undefined,
        actions: (canAnswer || forPerson.length > 0) && (
          <>
            {canAnswer ? (
              <AnswerAction
                key={`${action.sinceMs} ${action.title}`}
                what={nameOf(action)}
                onAnswer={onAnswer}
              />
            ) : null}
            {forPerson.length > 0 ? (
              <>
                <DetailsTrigger of={action.title} />
                {stopButton(
                  forPerson.filter(
                    (entry) =>
                      entry.canStop &&
                      !entry.askFirst &&
                      entry.kind !== 'server',
                  ),
                )}
              </>
            ) : null}
          </>
        ),
        // The turn it woke can still say it again, with nothing here meanwhile.
        details:
          forPerson.length > 0
            ? details(forPerson, `For: ${action.title}`)
            : undefined,
      }
    : null
  if (attention && actionLine) lines.push(actionLine)
  if (limit) {
    lines.push(limitLine(limit, readOnly))
  }

  const work = entries.filter(
    ({ state, needsPerson }) =>
      state !== 'needs_you' && !(action && needsPerson),
  )
  const line = workLine(work, Date.now() + skewMs)
  const unchecked = unread
    ? "Couldn't check what this chat waits for"
    : uncheckedWords(list?.unknown ?? [], lostCommands)
  if (line) {
    // Only what the line names; the rest has its Stop in Details. Servers run
    // on: whoever wants one gone stops it by name.
    const stoppable = line.about.filter(
      (entry) => entry.canStop && !entry.askFirst && entry.kind !== 'server',
    )
    const notes = [line.detail, unchecked].filter((note) => note != null)
    lines.push({
      id: 'work',
      icon: lineIcon(line.about, line.state),
      title: line.short ? (
        <>
          <span className="hidden @md/now:inline">{line.title}</span>
          <span className="@md/now:hidden">{line.short}</span>
        </>
      ) : (
        line.title
      ),
      problem: stopProblem(work),
      description:
        notes.length > 0
          ? notes.map((note, index) => (
              <Fragment key={note}>
                {index > 0 ? ' · ' : null}
                {note}
              </Fragment>
            ))
          : undefined,
      clock:
        line.sinceMs !== undefined ? (
          <Elapsed since={line.sinceMs} skewMs={skewMs} />
        ) : undefined,
      actions: (
        <>
          <DetailsTrigger hidden={repeats(work)} />
          {stopButton(stoppable)}
        </>
      ),
      details: details(work),
    })
  } else if (unchecked) {
    lines.push({
      id: 'unchecked',
      icon: <TriangleAlert />,
      title: unchecked,
      actions: <TryAgain readAgain={readAgain} />,
    })
  }

  return (
    <>
      <ThreadNow attention={attention ?? actionLine} lines={lines} />
      <ConfirmDialog
        open={asking !== null}
        onOpenChange={(isOpen) => {
          if (!isOpen) setAsking(null)
        }}
        title={`Stop ${asking?.title ?? 'it'}?`}
        description="Something iii didn't start may end with it."
        confirmLabel="Stop"
        tone="danger"
        onConfirm={async () => {
          const why = asking && (await stop([asking], true))
          // The dialog stays open and says so.
          if (why) throw new Error(why)
        }}
      />
    </>
  )
}

function lineIcon(
  about: readonly WaitingEntry[],
  state: 'waiting' | 'running' | 'stuck',
): ReactNode {
  if (state === 'stuck') return <TriangleAlert className="text-warn" />
  const [only] = about
  return about.every((entry) => entry.kind === only.kind) ? (
    <EntryIcon entry={only} />
  ) : (
    <CircleDashed />
  )
}

/** The list, without what the running turn started itself. */
function shownEntries({ list }: Waiting, running: boolean): WaitingEntry[] {
  if (!list) return []
  return running ? besideTurn(list.entries, list.turnStartedMs) : list.entries
}

/** What the button that jumps to the end says while the row is out of sight. */
export function waitingSummary(
  waiting: Waiting,
  conversationId: string,
  running: boolean,
): string | null {
  const entries = shownEntries(waiting, running)
  if (
    ownAction(entries, conversationId) ||
    needingYou(entries, conversationId).length > 0
  )
    return 'Waits for you'
  const line = workLine(
    entries.filter((entry) => entry.state !== 'needs_you'),
    Date.now(),
  )
  if (line?.state !== 'waiting') return null
  const until = line.about.length === 1 ? line.about[0].untilMs : undefined
  return until && line.about[0].kind === 'timer'
    ? `Waiting until ${clockTime(until, Date.now())}`
    : 'Waiting'
}
