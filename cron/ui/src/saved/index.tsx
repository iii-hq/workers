/**
 * The saved schedules, as a list: when each runs, how its latest run went and
 * the chat it writes into, a switch, and Edit, Run now and Delete. Saving asks
 * the cron worker itself; no agent is in between.
 *
 * The list, the examples and the editor follow T3 Code's scheduled tasks (MIT,
 * Copyright (c) 2026 T3 Tools Inc.).
 */

import {
  Badge,
  Button,
  ConfirmDialog,
  type Host,
  ShadcnDropdownMenu,
  ShadcnDropdownMenuContent,
  ShadcnDropdownMenuItem,
  ShadcnDropdownMenuSeparator,
  ShadcnDropdownMenuTrigger,
  Skeleton,
  StatusPanel,
  Switch,
  uiClasses,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useDateTimeFormat, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { EllipsisVertical, Pencil, Play, Trash2 } from '@iii-workers/icons'
import { useCallback, useEffect, useState } from 'react'
import {
  canRun,
  chatToOpen,
  readSaved,
  runLabel,
  type Schedule,
  scheduleLine,
  viewerTimezone,
  wentWrong,
  works,
} from '../lib/schedules'
import { type Draft, TEMPLATES } from './draft'
import { ScheduleEditor } from './editor'
import { WebhookDialog, WebhookStatus } from './webhook'

/** What the editor is open on: a schedule by its id, or a new one, from an example or empty. */
export type Editing = { id: string } | { from?: Partial<Draft> }

const RUN_LABELS: Record<string, string> = {
  running: 'Running',
  ok: 'Succeeded',
  failed: 'Failed',
  blocked: 'Blocked',
  interrupted: 'Interrupted',
  skipped: 'Skipped',
  missed: 'Missed',
}

let instances = 0

/** Every saved schedule, live. */
export function useSavedSchedules(host: Host) {
  const [handlerId] = useState(() => `iii::cron_ui_saved_${++instances}`)
  const { data, loading, error, refresh } = useWorkerLive({
    iii: host.iii,
    handlerId,
    sources: ['cron::on-schedule-changed', 'cron::on-run'],
    fetch: async () => readSaved(await host.iii.call('cron::schedules::list', { viewer_timezone: viewerTimezone() })),
  })
  // The first read is waited for, and one somebody asked for. Each run is told
  // twice, and what is read for that is nobody's to wait for.
  const [awaited, setAwaited] = useState(true)
  useEffect(() => {
    if (!loading) setAwaited(false)
  }, [loading])
  const ask = useCallback(() => {
    setAwaited(true)
    refresh()
  }, [refresh])
  return {
    schedules: data?.schedules ?? null,
    store: data?.store ?? 'ready',
    durable: data?.durable ?? true,
    loading: loading && awaited,
    error,
    refresh: ask,
  }
}

export function SavedSchedules({
  host,
  saved,
  query,
  now,
  conversationId,
  editing,
  onEdit,
  setDirty,
}: {
  host: Host
  saved: ReturnType<typeof useSavedSchedules>
  query: string
  now: number
  conversationId?: string | null
  editing: Editing | null
  onEdit: (editing: Editing | null) => void
  /** The page's own: closing it asks first while the editor holds something unsaved. */
  setDirty?: (dirty: boolean | string) => void
}) {
  const { schedules, store, durable, error, refresh } = saved
  // Times are written the way the person chose: draw again when that changes.
  useDateTimeFormat()
  const needle = query.trim().toLowerCase()
  const shown = (schedules ?? []).filter((schedule) => schedule.name.toLowerCase().includes(needle))
  return (
    <>
      {error ? (
        <StatusPanel role="alert" variant="alert" headline="Could not read the saved schedules" detail={error} />
      ) : null}
      {store === 'none' ? (
        <StatusPanel
          variant="warn"
          headline="Schedules cannot be saved"
          detail="The state worker, which keeps them, is not on this engine."
        />
      ) : store === 'starting' ? (
        <StatusPanel variant="info" headline="The state worker is starting" detail="It keeps the saved schedules." />
      ) : durable ? null : (
        <StatusPanel
          variant="warn"
          headline="Saved only until the state worker stops"
          detail="It keeps everything in memory here."
        />
      )}
      {schedules === null ? (
        error ? null : (
          <div className="cron-ui-skeletons">
            <Skeleton className="cron-ui-skeleton" />
            <Skeleton className="cron-ui-skeleton" />
          </div>
        )
      ) : schedules.length === 0 ? (
        store === 'ready' && <Examples onUse={(from) => onEdit({ from })} />
      ) : shown.length === 0 ? (
        <p className="cron-saved-none">No saved schedule is called that.</p>
      ) : (
        <ul className="cron-saved-list">
          {shown.map((schedule) => (
            <SavedRow
              key={schedule.id}
              host={host}
              schedule={schedule}
              now={now}
              onEdit={() => onEdit({ id: schedule.id })}
              onChanged={refresh}
            />
          ))}
        </ul>
      )}
      {editing ? (
        <ScheduleEditor
          key={'id' in editing ? editing.id : 'new'}
          host={host}
          editing={editing}
          conversationId={conversationId}
          onClose={() => onEdit(null)}
          onSaved={refresh}
          setDirty={setDirty}
        />
      ) : null}
    </>
  )
}

function Examples({ onUse }: { onUse: (from: Partial<Draft>) => void }) {
  return (
    <section className="cron-saved-examples" aria-label="Start from an example">
      <h2 className={uiClasses.fieldLabel}>Start from an example</h2>
      <ul>
        {TEMPLATES.map(({ title, prompt, when, times }) => (
          <li key={title}>
            <span className="cron-saved-name">{title}</span>
            <span className="cron-saved-line">{prompt}</span>
            <Badge>{when}</Badge>
            <Button
              variant="ghost"
              size="sm"
              aria-label={`Use the example ${title}`}
              onClick={() => onUse({ name: title, prompt, ...times })}
            >
              Use example
            </Button>
          </li>
        ))}
      </ul>
    </section>
  )
}

function SavedRow({
  host,
  schedule,
  now,
  onEdit,
  onChanged,
}: {
  host: Host
  schedule: Schedule
  now: number
  onEdit: () => void
  onChanged: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [refused, setRefused] = useState<string>()
  const [deleting, setDeleting] = useState(false)
  const [webhook, setWebhook] = useState(false)
  const ask = async (functionId: string) => {
    if (busy) return
    setBusy(true)
    setRefused(undefined)
    try {
      await host.iii.call(functionId, { id: schedule.id })
    } catch (error) {
      setRefused(errorMessage(error))
    } finally {
      setBusy(false)
      onChanged()
    }
  }
  const { broken, last } = schedule
  const chat = chatToOpen(schedule)
  // While it waits, what went wrong before is no news: it goes on by itself.
  const working = works(schedule)
  const waits = schedule.waiting !== undefined && !working
  const status = working ? 'running' : waits && wentWrong(last?.status) ? undefined : last?.status
  const result = last?.nothingToDo ? 'Nothing to do' : last?.quiet ? 'Nothing to report' : undefined
  const open = host.chat?.openConversation ?? host.chat?.selectConversation
  return (
    <li className="cron-saved-row" data-paused={schedule.enabled ? undefined : ''}>
      <div className="cron-saved-text">
        <span className="cron-saved-name">{schedule.name}</span>
        <span className="cron-saved-line">
          {broken ? 'Can’t run' : scheduleLine(schedule, viewerTimezone(), now)}
          {schedule.webhook ? <WebhookStatus host={host} schedule={schedule} /> : null}
          {schedule.functionId ? ` · calls ${schedule.functionId}` : ''}
        </span>
        {schedule.freshSession ? <span className="cron-saved-line">Each run starts fresh in its chat.</span> : null}
        {broken || status || chat || waits ? (
          <span className="cron-saved-facts">
            {waits ? <Badge variant="warn">Waiting</Badge> : null}
            {status && !broken ? (
              <Badge variant={wentWrong(status) ? 'alert' : status === 'ok' ? 'ok' : 'default'}>
                {status === 'ok' && result ? result : (RUN_LABELS[status] ?? status)}
              </Badge>
            ) : null}
            {!working && last?.webhook ? <span>From a webhook</span> : null}
            {chat && open ? (
              <button type="button" className="cron-saved-link" onClick={() => open(chat)}>
                {schedule.chat ? 'Open its chat' : 'Open its latest chat'}
              </button>
            ) : null}
          </span>
        ) : null}
        {status === 'ok' && !broken && last?.nothingToDo && last.reason ? (
          <span className="cron-saved-line">{last.reason}</span>
        ) : null}
        <p role="status" className="cron-ctx-error">
          {refused ?? broken ?? (status !== 'running' && wentWrong(status) ? last?.error : undefined)}
        </p>
      </div>
      {broken ? null : (
        <Switch
          checked={schedule.enabled}
          aria-label={schedule.name}
          aria-busy={busy || undefined}
          onChange={(event) => void ask(event.target.checked ? 'cron::schedules::resume' : 'cron::schedules::pause')}
        />
      )}
      <ShadcnDropdownMenu>
        <ShadcnDropdownMenuTrigger
          render={
            <button type="button" className="cron-saved-menu" aria-label={`Actions for ${schedule.name}`}>
              <EllipsisVertical className={uiClasses.icon} aria-hidden />
            </button>
          }
        />
        <ShadcnDropdownMenuContent align="end">
          {broken ? null : (
            <>
              <ShadcnDropdownMenuItem onClick={onEdit}>
                <Pencil aria-hidden />
                Edit
              </ShadcnDropdownMenuItem>
              {!schedule.functionId && schedule.revision ? (
                <ShadcnDropdownMenuItem onClick={() => setWebhook(true)}>Webhook</ShadcnDropdownMenuItem>
              ) : null}
              <ShadcnDropdownMenuItem disabled={!canRun(schedule)} onClick={() => void ask('cron::schedules::run')}>
                <Play aria-hidden />
                {runLabel(schedule)}
              </ShadcnDropdownMenuItem>
              <ShadcnDropdownMenuSeparator />
            </>
          )}
          <ShadcnDropdownMenuItem variant="destructive" onClick={() => setDeleting(true)}>
            <Trash2 aria-hidden />
            Delete
          </ShadcnDropdownMenuItem>
        </ShadcnDropdownMenuContent>
      </ShadcnDropdownMenu>
      {webhook ? (
        <WebhookDialog
          host={host}
          schedule={schedule}
          onClose={() => {
            setWebhook(false)
            onChanged()
          }}
        />
      ) : null}
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={`Delete ${schedule.name}?`}
        description="Its history goes too, and this cannot be undone. A run at work goes on, one that waits ends, and its chats stay."
        confirmLabel="Delete"
        tone="danger"
        onConfirm={async () => {
          await host.iii.call('cron::schedules::delete', { id: schedule.id })
          onChanged()
        }}
      />
    </li>
  )
}

/** The minute, for a page that is not the panel: what "in 12m" is counted from. */
export function useNow(read: unknown): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [read])
  return now
}
