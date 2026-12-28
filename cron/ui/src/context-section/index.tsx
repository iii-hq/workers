/**
 * The Schedules section of the chat's Context panel: the saved schedules that
 * write into this chat, each with when it runs next, a button to run it now
 * and a switch. The console draws the header from `setSummary`.
 *
 * The row follows T3 Code's automations panel (MIT, Copyright (c) 2026 T3
 * Tools Inc.).
 */

import type { ContextSectionProps, Host } from '@iii-dev/console-ui'
import { StatusDot, Switch, Tooltip, TooltipContent, TooltipTrigger, uiClasses } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { CalendarClock, Pencil, Play, Settings2 } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { nextOf, runWords, type Schedule, scheduleLine, untilRun, viewerTimezone, wentWrong } from '../lib/schedules'
import { useChatSchedules } from './use-chat-schedules'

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
    render: Render,
  })
}

type DotTone = 'accent' | 'ok' | 'alert' | 'warn' | 'ghost'

function dotTone(schedule: Schedule): DotTone {
  if (schedule.running > 0) return 'accent'
  const status = schedule.last?.status
  if (schedule.waiting) return 'warn'
  if (wentWrong(status)) return 'alert'
  if (status === 'missed') return 'warn'
  return status === 'ok' ? 'ok' : 'ghost'
}

export function SchedulesSection({
  iii,
  openPage,
  sessionId,
  active,
  isStreaming,
  setSummary,
}: ContextSectionProps & {
  iii: Host['iii']
  /** Opens the schedules page, on the editor of the schedule with this id; absent on an older console. */
  openPage?: (id?: string) => void
}) {
  const { schedules, error, refresh, now } = useChatSchedules({ iii, sessionId, active, isStreaming })
  // Times are written the way the person chose: draw again when that changes.
  useDateTimeFormat()

  const count = schedules.length
  const running = schedules.filter((schedule) => schedule.running > 0).length
  const failed = schedules.filter((schedule) => dotTone(schedule) === 'alert').length
  const next = Math.min(...schedules.map((schedule) => nextOf(schedule) ?? Infinity))
  const brief = [failed > 0 ? `${failed} failed` : '', Number.isFinite(next) ? `next ${untilRun(next, now)}` : '']
    .filter(Boolean)
    .join(' · ')
  useEffect(() => {
    setSummary({
      count,
      // A list that cannot be read may hold some: that is said, not left out.
      empty: count === 0 && !error,
      brief: brief || undefined,
      tone: failed > 0 ? 'alert' : undefined,
      live: running > 0 ? `${running} running` : undefined,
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
        </ul>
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
          <StatusDot tone={dotTone(schedule)} pulse={schedule.running > 0} className="cron-ctx-dot" aria-hidden />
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
                aria-label={`Run ${schedule.name} now${schedule.waiting ? ' anyway' : ''}`}
                aria-disabled={busy || schedule.running > 0 || undefined}
                onClick={() => {
                  if (schedule.running === 0) void ask('cron::schedules::run')
                }}
              >
                <Play aria-hidden />
              </button>
            }
          />
          <TooltipContent side="bottom">
            {schedule.running > 0 ? 'Running now' : schedule.waiting ? 'Run now anyway' : 'Run now'}
          </TooltipContent>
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
