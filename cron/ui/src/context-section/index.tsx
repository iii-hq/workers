/**
 * The Schedules section of the chat's Context panel: what comes back to this
 * chat at a time. The saved schedules that write into it, each with when it
 * runs next, a button to run it now and a switch; and the reminders its agent
 * set (`harness::observe` on `cron::on-tick`, or once on `harness::on-timer`),
 * which open in the console's own dialog. The console draws the header from `setSummary`.
 *
 * The row follows T3 Code's automations panel (MIT, Copyright (c) 2026 T3
 * Tools Inc.).
 */

import type { ContextSectionObserver, ContextSectionProps, Host } from '@iii-dev/console-ui'
import { StatusDot, Switch, Tooltip, TooltipContent, TooltipTrigger, uiClasses } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { CalendarClock, Pencil, Play, Settings2, X } from '@iii-workers/icons'
import { useLayoutEffect, useState } from 'react'
import { ON_TICK_FN } from '../lib/api'
import { describeCron } from '../lib/cron'
import {
  cadenceLabel,
  canRun,
  nextOf,
  runLabel,
  runWords,
  type Schedule,
  scheduleLine,
  type Timing,
  untilRun,
  viewerTimezone,
  wentWrong,
  works,
} from '../lib/schedules'
import { useChatSchedules } from './use-chat-schedules'

/** The harness's one-shot deadline; its args are `{ at }`. */
const ON_TIMER_FN = 'harness::on-timer'

/** Adds the section where the console has the slot; `undefined` on an older console. */
export function registerSchedulesSection(host: Host): (() => void) | undefined {
  const { panels } = host
  const openPage =
    panels && ((id?: string) => panels.open({ pageId: 'cron', context: { action: 'saved', ...(id ? { id } : {}) } }))
  function Render(props: ContextSectionProps) {
    return <SchedulesSection {...props} iii={host.iii} openPage={openPage} />
  }
  return host.chat?.registerContextSection?.({
    id: 'cron-schedules',
    title: 'Schedules',
    // Between Project (800) and Changes (900).
    order: 860,
    observes: [ON_TICK_FN, ON_TIMER_FN],
    render: Render,
  })
}

type DotTone = 'accent' | 'ok' | 'alert' | 'warn' | 'ghost'

function dotTone(schedule: Schedule): DotTone {
  if (works(schedule)) return 'accent'
  const status = schedule.last?.status
  if (schedule.waiting) return 'warn'
  if (wentWrong(status)) return 'alert'
  if (status === 'missed') return 'warn'
  return status === 'ok' ? 'ok' : 'ghost'
}

/** Ended reminders listed before "Show more". */
const ENDED_CAP = 3
const NO_OBSERVERS: readonly ContextSectionObserver[] = []

export function SchedulesSection({
  iii,
  openPage,
  sessionId,
  active,
  isStreaming,
  setSummary,
  observers = NO_OBSERVERS,
  openObserver,
  removeObserver,
}: ContextSectionProps & {
  iii: Host['iii']
  /** Opens the schedules page, on the editor of the schedule with this id; absent on an older console. */
  openPage?: (id?: string) => void
}) {
  const { schedules, reminders, error, refresh, now } = useChatSchedules({
    iii,
    sessionId,
    active,
    isStreaming,
    observers,
  })
  // What still comes back first, then what has ended, the latest first. A timer
  // ends with its one run, so a long chat has many of those.
  const live = observers.filter((observer) => !observer.ended)
  const ended = observers.filter((observer) => observer.ended).reverse()
  const [allEnded, setAllEnded] = useState(false)
  const folded = ended.length > ENDED_CAP + 1 ? ended.length - ENDED_CAP : 0
  const rows = [...live, ...ended]
  // Times are written the way the person chose: draw again when that changes.
  useDateTimeFormat()

  const count = schedules.length + rows.length
  const running = schedules.filter(works).length
  const failed = schedules.filter((schedule) => dotTone(schedule) === 'alert').length
  const next = Math.min(
    ...schedules.map((schedule) => nextOf(schedule) ?? Infinity),
    ...rows.map((observer) => (observer.ended ? undefined : timingOf(observer, reminders)?.nextAt) ?? Infinity),
  )
  const brief = [failed > 0 ? `${failed} failed` : '', Number.isFinite(next) ? `next ${untilRun(next, now)}` : '']
    .filter(Boolean)
    .join(' · ')
  // Before the paint: until it says that it draws the reminders, the console
  // lists them under Observers.
  useLayoutEffect(() => {
    setSummary({
      count,
      // A list that cannot be read may hold some: that is said, not left out.
      empty: count === 0 && !error,
      brief: brief || undefined,
      tone: failed > 0 ? 'alert' : undefined,
      live: running > 0 ? `${running} running` : undefined,
      observers: true,
    })
  }, [setSummary, count, error, brief, failed, running])

  return (
    <>
      {count > 0 ? (
        <ul className="cron-ctx-list">
          {schedules.map((schedule) => (
            <ScheduleRow
              key={schedule.id}
              iii={iii}
              schedule={schedule}
              now={now}
              onEdit={openPage && (() => openPage(schedule.id))}
              onChanged={refresh}
            />
          ))}
          {rows.slice(0, allEnded ? undefined : rows.length - folded).map((observer) => (
            <ReminderRow
              key={observer.id}
              observer={observer}
              timing={timingOf(observer, reminders)}
              now={now}
              onOpen={openObserver}
              onRemove={removeObserver}
            />
          ))}
        </ul>
      ) : null}
      {folded > 0 ? (
        <button
          type="button"
          className={`${uiClasses.treeItem} cron-ctx-more`}
          aria-expanded={allEnded}
          onClick={() => setAllEnded(!allEnded)}
        >
          {allEnded ? 'Show less' : `Show ${folded} more that ended`}
        </button>
      ) : null}
      {error ? <p className="cron-ctx-error">Could not read the schedules: {error}</p> : null}
      {openPage && count > 0 ? (
        <button type="button" className={`${uiClasses.treeItem} cron-ctx-manage`} onClick={() => openPage()}>
          <Settings2 aria-hidden />
          Manage schedules
        </button>
      ) : null}
    </>
  )
}

function ScheduleRow({
  iii,
  schedule,
  now,
  onEdit,
  onChanged,
}: {
  iii: Host['iii']
  schedule: Schedule
  now: number
  onEdit?: () => void
  onChanged: () => void
}) {
  // Not `disabled` meanwhile: that would take the keyboard's focus away.
  const [busy, setBusy] = useState(false)
  const [refused, setRefused] = useState<string>()
  const ask = async (functionId: string) => {
    if (busy) return
    setBusy(true)
    setRefused(undefined)
    try {
      await iii.call(functionId, { id: schedule.id })
    } catch (error) {
      setRefused(errorMessage(error))
    } finally {
      setBusy(false)
      onChanged()
    }
  }
  const line = scheduleLine(schedule, viewerTimezone(), now)
  const state = runWords(schedule)
  return (
    <li className="cron-ctx-item">
      <div className={`${uiClasses.treeItem} cron-ctx-row`}>
        <span className="cron-ctx-icon">
          <CalendarClock aria-hidden />
          <StatusDot tone={dotTone(schedule)} pulse={works(schedule)} className="cron-ctx-dot" aria-hidden />
        </span>
        <span className="cron-ctx-text" title={`${schedule.name}\n${line}\n${state}`}>
          <span className="cron-ctx-name">{schedule.name}</span>
          <span className="cron-ctx-line">{line}</span>
          <span className="cron-ui-sr">{state}</span>
        </span>
        {onEdit ? (
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  className={`${uiClasses.treeItemAction} cron-ctx-run`}
                  aria-label={`Edit ${schedule.name}`}
                  onClick={onEdit}
                >
                  <Pencil aria-hidden />
                </button>
              }
            />
            <TooltipContent side="bottom">Edit</TooltipContent>
          </Tooltip>
        ) : null}
        <Tooltip>
          <TooltipTrigger
            render={
              <button
                type="button"
                className={`${uiClasses.treeItemAction} cron-ctx-run`}
                aria-label={runLabel(schedule, schedule.name)}
                aria-disabled={busy || !canRun(schedule) || undefined}
                onClick={() => {
                  if (canRun(schedule)) void ask('cron::schedules::run')
                }}
              >
                <Play aria-hidden />
              </button>
            }
          />
          <TooltipContent side="bottom">{canRun(schedule) ? runLabel(schedule) : state}</TooltipContent>
        </Tooltip>
        <Switch
          checked={schedule.enabled}
          aria-busy={busy || undefined}
          aria-label={schedule.name}
          onChange={(event) => void ask(event.target.checked ? 'cron::schedules::resume' : 'cron::schedules::pause')}
        />
      </div>
      <p role="status" className="cron-ctx-error">
        {refused}
      </p>
    </li>
  )
}

/** When a reminder runs: a timer says it itself, a tick's is the cron worker's to say. */
function timingOf(observer: ContextSectionObserver, reminders: ReadonlyMap<string, Timing>): Timing | undefined {
  const at = observer.args?.at
  if (observer.functionId !== ON_TIMER_FN || typeof at !== 'number') return reminders.get(observer.id)
  return { expression: '', timezone: 'UTC', cadence: { kind: 'once', at }, nextAt: at }
}

/** What an expression alone says: an observer's is read in UTC, so a time of day says that. */
function writtenCadence(expression: unknown): string {
  if (typeof expression !== 'string' || !expression.trim()) return 'At a set time'
  const words = describeCron(expression)
  return words && !/\d:\d/.test(words) ? words : `${words ?? expression} UTC`
}

/** When a reminder comes, as far as it is known: by the worker, else by its expression alone. */
function reminderLine(observer: ContextSectionObserver, timing: Timing | undefined, now: number): string {
  const cadence = timing ? cadenceLabel(timing, viewerTimezone(), now) : writtenCadence(observer.args?.expression)
  if (observer.ended) return `${cadence} · ended`
  return timing?.nextAt === undefined ? cadence : `${cadence} · next ${untilRun(timing.nextAt, now)}`
}

/** A reminder the chat's agent set. It can be looked at and removed; only saved schedules pause. */
function ReminderRow({
  observer,
  timing,
  now,
  onOpen,
  onRemove,
}: {
  observer: ContextSectionObserver
  timing: Timing | undefined
  now: number
  onOpen?: (id: string) => void
  onRemove?: (id: string) => void
}) {
  const line = reminderLine(observer, timing, now)
  const events = observer.events > 0 ? `, ${observer.events} ${observer.events === 1 ? 'event' : 'events'} here` : ''
  const state = `Set by this chat's agent${events}`
  return (
    <li className="cron-ctx-item">
      <div className={`${uiClasses.treeItem} cron-ctx-row`} data-ended={observer.ended ? '' : undefined}>
        <button
          type="button"
          className="cron-ctx-open"
          title={`${observer.label}\n${line}\n${state}`}
          aria-label={`Show ${observer.label}, ${line}`}
          onClick={() => onOpen?.(observer.id)}
        >
          <span className="cron-ctx-icon">
            <CalendarClock aria-hidden />
          </span>
          <span className="cron-ctx-text">
            <span className="cron-ctx-name">{observer.label}</span>
            <span className="cron-ctx-line">{line}</span>
          </span>
        </button>
        {observer.removable && onRemove ? (
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  className={`${uiClasses.treeItemAction} cron-ctx-run`}
                  aria-label={`Remove ${observer.label}`}
                  onClick={() => onRemove(observer.id)}
                >
                  <X aria-hidden />
                </button>
              }
            />
            <TooltipContent side="bottom">Remove</TooltipContent>
          </Tooltip>
        ) : null}
      </div>
    </li>
  )
}
