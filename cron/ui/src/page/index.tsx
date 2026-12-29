import {
  Button,
  EmptyState,
  Eyebrow,
  type Host,
  IconButton,
  List,
  type ObserveSource,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  SearchField,
  SegmentedControl,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Skeleton,
  StatusPanel,
  Table,
  TableBody,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
  uiClasses,
} from '@iii-dev/console-ui'
import { copyText, errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { ChevronLeft, Clock, Plus, RefreshCw, Sparkles, X } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  allowScheduleCalls,
  createSchedule,
  listAllSchedules,
  listFunctions,
  listSystemCronObservers,
  ON_TICK_FN,
  removeSessionCronTask,
  resolveModel,
  SCHEDULE_SESSION_METADATA,
  type SessionCronTask,
  type SystemCronObserver,
  sendToSession,
  waitForSchedule,
} from '../lib/api'
import { nextCronRun } from '../lib/cron'
import {
  createSchedulePrompt,
  manualSchedulePrompt,
  replaceSchedulePrompt,
} from '../lib/prompts'
import { ObserverDetail, TaskDetail } from './detail'
import { ManualTaskForm, type ManualTaskSpec } from './manual-form'
import { parseCronPanelContext } from './panel-context'
import {
  cadenceLabel,
  ObserverListRow,
  ObserverRow,
  TaskListRow,
  TaskRow,
} from './rows'
import {
  byNextRun,
  countByStatus,
  type Filter,
  matchesFilter,
  matchesObserverQuery,
  matchesQuery,
} from './status'

type View = 'tasks' | 'observers'
type Feedback = {
  tone: 'info' | 'success' | 'warn' | 'alert'
  message: string
  detail?: string
  /** The chat to open from the banner: where a schedule is being made. */
  sessionId?: string
}
type Inspector =
  | { kind: 'new' }
  | { kind: 'task'; task: SessionCronTask }
  | { kind: 'observer'; observer: SystemCronObserver }
  | null

let mountSequence = 0

/** Observe a function with a browser-local handler, following the console's
    own convention: `on()` registers under `<fn>::<browserId>`, so the observer
    must target that id, and the observer is disposed before the handler. */
function subscribe<T>(
  host: Host,
  handlerId: string,
  source: ObserveSource,
  onEvent: (event: T) => void,
): () => void {
  const offHandler = host.iii.on<T>(handlerId, onEvent)
  const offObserver = host.iii.observe(
    source,
    `${handlerId}::${host.iii.browserId}`,
  )
  return () => {
    try {
      offObserver()
    } finally {
      offHandler()
    }
  }
}

/** Starting points under the empty composer: a short label, and the
    sentence it puts in the field for the user to adjust. */
const ROUTINE_IDEAS: ReadonlyArray<{ label: string; request: string }> = [
  {
    label: 'Summarize new PRs each weekday',
    request: 'Every weekday at 9:00, summarize the pull requests opened since yesterday',
  },
  {
    label: 'Check the build hourly',
    request: 'Every hour, check the latest build and tell me only if it failed',
  },
  {
    label: 'List stale branches on Mondays',
    request: 'Every Monday at 10:00, list branches with no commits in two weeks',
  },
]

export function CronSchedulesPage({
  host,
  panelSide = 'left',
  onRequestClose,
  conversationId,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const [view, setView] = useState<View>('tasks')
  const [instanceId] = useState(() => ++mountSequence)
  const [taskDetails] = useState(() => new WeakMap<object, SessionCronTask>())
  const [observerDetails] = useState(() => new WeakMap<object, SystemCronObserver>())
  const taskList = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::cron_ui_observers_changed_${instanceId}`,
    sources: ['harness::on-observers-changed'],
    remember: ['cron:schedules', conversationId ?? null],
    fetch: async () => (await listAllSchedules(host, conversationId ?? undefined)).map((task) => {
      const { sessionTitle: _title, conditions: _conditions, ...row } = task
      taskDetails.set(row, task)
      return row
    }),
  })
  const observerList = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::cron_ui_system_${instanceId}`,
    sources: [],
    remember: ['engine::observers::list', ON_TICK_FN, 'system'],
    fetch: async () => (await listSystemCronObservers(host)).map((observer) => {
      const { filters: _filters, state: _state, ...row } = observer
      observerDetails.set(row, observer)
      return row
    }),
  })
  const catalog = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::cron_ui_functions_${instanceId}`,
    sources: [],
    fetch: () => listFunctions(host),
  })
  const { refresh: refreshTasks, loading: tasksLoading, error: tasksError, fresh: tasksFresh } = taskList
  const { refresh: refreshObservers, loading: observersLoading, error: observersError, fresh: observersFresh } = observerList
  const { refresh: refreshFunctions } = catalog
  const tasks = useMemo(() => (taskList.data ?? []).map((row): SessionCronTask =>
    (tasksFresh && taskDetails.get(row)) || { ...row, conditions: [] },
  ), [taskList.data, taskDetails, tasksFresh])
  const observers = useMemo(() => (observerList.data ?? []).map((row): SystemCronObserver =>
    (observersFresh && observerDetails.get(row)) || { ...row, state: 'unknown' },
  ), [observerList.data, observerDetails, observersFresh])
  const catalogReady = catalog.fresh && !catalog.loading && !catalog.error
  const functions = catalogReady ? catalog.data ?? [] : []
  const [query, setQuery] = useState('')
  const [composer, setComposer] = useState('')
  const [sending, setSending] = useState(false)
  const [following, setFollowing] = useState<string | null>(null)
  const [feedback, setFeedback] = useState<Feedback | null>(null)
  const [inspector, setInspector] = useState<Inspector>(null)
  const [replacementTask, setReplacementTask] =
    useState<SessionCronTask | null>(null)
  const [statusFilter, setStatusFilter] = useState<Filter>('all')
  const { ref: layoutRef, narrow } = useContainerNarrow({ below: 760 })
  const [now, setNow] = useState(() => new Date())
  /** The schedule session a send is waiting on. `harness::send` resolves only
      when the whole turn is done, so following its answer would leave the
      operator on an unrelated chat for the length of a turn.
      `session::on-created` is called as soon as the session exists, which is both
      the moment worth following and the last moment before the turn's first
      call meets the approval gate. */
  const awaitedSession = useRef<{ title: string; since: number } | null>(null)

  const sendRequest = useRef(0)
  const focusFrame = useRef(0)
  const focusNextFrame = useCallback((fn: () => void) => {
    window.cancelAnimationFrame(focusFrame.current)
    focusFrame.current = window.requestAnimationFrame(fn)
  }, [])
  useEffect(() => () => {
    window.cancelAnimationFrame(focusFrame.current)
    sendRequest.current++
    awaitedSession.current = null
  }, [])
  const inspectorRef = useRef<HTMLElement | null>(null)
  const lastFocus = useRef<HTMLElement | null>(null)
  const composerRef = useRef<HTMLTextAreaElement | null>(null)
  const searchRef = useRef<HTMLInputElement | null>(null)
  const openConversationRef = useRef<(sessionId: string) => void>(() => {})

  /** A schedule runs in a session of its own, and a session that has never
      taken a turn inherits no model — so a send has to name one. The operator's
      last pick is the only defensible source: choosing off the catalogue looks
      helpful until the guess lands on a model that cannot emit a function call
      and the whole turn is spent failing to schedule anything. */
  const model = resolveModel(host, conversationId)

  const requireModel = (): string | undefined => {
    if (!model) {
      setFeedback({
        tone: 'alert',
        message:
          'No model chosen yet. Pick one in a chat composer, then schedule.',
      })
      setSending(false)
    }
    return model
  }

  const openInspector = useCallback((next: Exclude<Inspector, null>) => {
    lastFocus.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null
    setInspector(next)
  }, [])

  const closeInspector = useCallback(() => {
    setInspector(null)
    const target = lastFocus.current
    lastFocus.current = null
    focusNextFrame(() => {
      if (target?.isConnected) target.focus()
    })
  }, [focusNextFrame])

  const refreshAll = useCallback(() => {
    refreshTasks()
    refreshObservers()
    refreshFunctions()
    setNow(new Date())
  }, [refreshTasks, refreshObservers, refreshFunctions])

  useEffect(() => {
    // Relative labels move at minute granularity, and a hidden tab moves
    // nothing anybody can see.
    const tick = () => {
      if (!document.hidden) setNow(new Date())
    }
    tick()
    const interval = window.setInterval(tick, 60_000)
    const onVisible = () => tick()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.clearInterval(interval)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])

  const inspectorIdentity =
    inspector?.kind === 'task'
      ? `task:${inspector.task.observerId}`
      : inspector?.kind === 'observer'
        ? `observer:${inspector.observer.id}`
        : (inspector?.kind ?? '')

  useEffect(() => {
    if (!narrow || !inspectorIdentity) return
    const frame = window.requestAnimationFrame(() => {
      inspectorRef.current
        ?.querySelector<HTMLElement>(
          'button, input, textarea, [tabindex]:not([tabindex="-1"])',
        )
        ?.focus()
    })
    return () => window.cancelAnimationFrame(frame)
  }, [narrow, inspectorIdentity])

  useEffect(() => {
    setInspector((current) => {
      if (current?.kind === 'task') {
        const next = tasks.find(
          (task) => task.observerId === current.task.observerId,
        )
        if (next)
          return next === current.task ? current : { kind: 'task', task: next }
        return tasksLoading && !tasksFresh ? current : null
      }
      if (current?.kind === 'observer') {
        const next = observers.find(
          (observer) => observer.id === current.observer.id,
        )
        if (next)
          return next === current.observer
            ? current
            : { kind: 'observer', observer: next }
        return observersLoading && !observersFresh ? current : null
      }
      return current
    })
  }, [tasks, observers, tasksLoading, observersLoading, tasksFresh, observersFresh])

  useEffect(
    () =>
      subscribe<{ session_id?: string; title?: string; created_at?: number }>(
        host,
        `iii::cron_ui_session_created_${instanceId}`,
        {
          function_id: 'session::on-created',
          filters: Object.fromEntries(
            Object.entries(SCHEDULE_SESSION_METADATA).map(([key, value]) => [
              `input.session_metadata.${key}`,
              { $eq: value },
            ]),
          ),
        },
        (event) => {
          const awaited = awaitedSession.current
          if (!awaited || !event?.session_id) return
          if (event.title !== awaited.title) return
          if ((event.created_at ?? 0) < awaited.since) return
          awaitedSession.current = null
          void allowScheduleCalls(host, event.session_id)
          openConversationRef.current(event.session_id)
        },
      ),
    [host, instanceId],
  )

  /** "Sent" is not "scheduled": follow the schedule session's turn and say
      what came of it — the new row, or the agent's reason for not making it. */
  const followSchedule = (sessionId: string) => {
    setFeedback({
      tone: 'info',
      message: 'Creating the schedule in its own chat. It appears here once the agent has added it.',
      sessionId,
    })
    setFollowing(sessionId)
  }

  useEffect(() => {
    if (!following) return
    const sessionId = following
    const request = sendRequest.current
    let active = true
    let timer: number | undefined
    const cancelled = () => !active || request !== sendRequest.current
    void waitForSchedule(host, sessionId, {
      cancelled,
      sleep: (ms) => new Promise((resolve) => {
        if (cancelled()) return resolve()
        timer = window.setTimeout(resolve, ms)
      }),
    }).then((outcome) => {
      if (cancelled()) return
      setFollowing(null)
      if (outcome.status === 'created') {
        setFeedback({
          tone: 'success',
          message: `Scheduled ${outcome.task.label ?? 'the task'}: ${cadenceLabel(outcome.task.expression).toLowerCase()}.`,
        })
        void refreshTasks()
      } else if (outcome.status === 'failed') {
        setFeedback({
          tone: 'alert',
          message: 'The schedule was not created.',
          detail: outcome.reply,
          sessionId,
        })
      } else {
        setFeedback({
          tone: 'warn',
          message: 'The agent has not added the schedule yet. Open its chat to follow it.',
          sessionId,
        })
      }
    })
    return () => {
      active = false
      window.clearTimeout(timer)
    }
  }, [host, following, refreshTasks])

  const canReplace = !replacementTask || (tasksFresh && tasks.some((task) =>
    task.sessionId === replacementTask.sessionId && task.observerId === replacementTask.observerId,
  ))
  const submitNaturalTask = async () => {
    const taskRequest = composer.trim()
    if (!taskRequest || sending || !canReplace) return
    setFollowing(null)
    const request = ++sendRequest.current
    const replacing = replacementTask
    setSending(true)
    setFeedback(null)
    try {
      const model = requireModel()
      if (!model) return
      const instruction = replacing
        ? replaceSchedulePrompt(replacing.observerId, taskRequest)
        : createSchedulePrompt(taskRequest)

      if (replacing) {
        await sendToSession(host, replacing.sessionId, instruction, model)
        if (request !== sendRequest.current) return
        openConversation(replacing.sessionId)
      } else {
        const title = taskRequest.slice(0, 72)
        awaitedSession.current = { title, since: Date.now() }
        const sessionId = await createSchedule(host, {
          title,
          instruction,
          model,
        })
        // Usually the observer got there first; this covers a session-manager
        // that does not host session::on-created.
        if (request !== sendRequest.current) return
        awaitedSession.current = null
        openConversation(sessionId)
        setComposer('')
        setReplacementTask(null)
        setSending(false)
        followSchedule(sessionId)
        return
      }
      if (request !== sendRequest.current) return
      setComposer('')
      setReplacementTask(null)
      setFeedback({
        tone: 'info',
        message:
          'Replacement sent to its chat. The old task is retired only after the new one is in place.',
        sessionId: replacing.sessionId,
      })
    } catch (error) {
      if (request !== sendRequest.current) return
      setFeedback({ tone: 'alert', message: errorMessage(error) })
    } finally {
      if (request === sendRequest.current) setSending(false)
    }
  }

  const sendManualTask = async (spec: ManualTaskSpec) => {
    if (spec.delivery === 'call' && !functions.some((fn) => fn.functionId === spec.functionId)) return
    setFollowing(null)
    const request = ++sendRequest.current
    setSending(true)
    setFeedback(null)
    try {
      const observation: Record<string, unknown> = {
        function_id: ON_TICK_FN,
        args: { expression: spec.expression },
        label: spec.label,
        once: false,
      }
      if (spec.maxFires) observation.lifecycle = { max_fires: spec.maxFires }
      if (spec.delivery === 'call') {
        observation.target = {
          function_id: spec.functionId,
          payload: spec.payload,
          event_into: spec.eventInto || '/cron_event',
        }
      }
      const model = requireModel()
      if (!model) return
      awaitedSession.current = { title: spec.label, since: Date.now() }
      const sessionId = await createSchedule(host, {
        title: spec.label,
        instruction: manualSchedulePrompt(observation),
        model,
        target: spec.delivery === 'call' ? spec.functionId : undefined,
      })
      if (request !== sendRequest.current) return
      awaitedSession.current = null
      openConversation(sessionId)
      closeInspector()
      setSending(false)
      followSchedule(sessionId)
    } catch (error) {
      if (request !== sendRequest.current) return
      setFeedback({ tone: 'alert', message: errorMessage(error) })
    } finally {
      if (request === sendRequest.current) setSending(false)
    }
  }

  const requestTaskChange = (task: SessionCronTask) => {
    if (!tasksFresh) return
    if (task.target) {
      setFeedback({
        tone: 'warn',
        message:
          'Call tasks cannot be replaced safely because Harness does not expose their stored payload template. Remove and recreate this task with the complete call settings.',
      })
      return
    }
    setView('tasks')
    setReplacementTask(task)
    setComposer('')
    setInspector(null)
    setFeedback({
      tone: 'warn',
      message:
        'Describe the complete replacement. Harness will retire the old task only after the new one is in place.',
    })
    focusNextFrame(() => composerRef.current?.focus())
  }

  const removeTask = async (task: SessionCronTask) => {
    if (!tasksFresh) return
    try {
      const removed = await removeSessionCronTask(
        host,
        task.sessionId,
        task.observerId,
      )
      setFeedback({
        tone: removed ? 'success' : 'warn',
        message: removed
          ? 'Scheduled task removed.'
          : 'The task was already retired.',
      })
      closeInspector()
      refreshTasks()
    } catch (error) {
      setFeedback({ tone: 'alert', message: errorMessage(error) })
    }
  }

  /** Show a schedule's own conversation. Older consoles have no such API, so
      the page degrades to leaving the workspace alone. */
  const openConversation = (sessionId: string) => {
    host.chat?.selectConversation?.(sessionId)
  }
  openConversationRef.current = openConversation

  const copyId = async (value: string) => {
    setFeedback(
      (await copyText(value))
        ? { tone: 'success', message: 'Observer id copied.' }
        : { tone: 'warn', message: 'Could not reach the clipboard.' },
    )
  }

  const handleInspectorKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      closeInspector()
      return
    }
    if (!narrow || event.key !== 'Tab' || !inspectorRef.current) return
    const focusable = [
      ...inspectorRef.current.querySelectorAll<HTMLElement>(
        'button, input, textarea, select, [href], [tabindex]:not([tabindex="-1"])',
      ),
    ].filter(
      (element) =>
        !element.matches(':disabled') && element.getClientRects().length > 0,
    )
    if (focusable.length === 0) {
      event.preventDefault()
      return
    }
    const first = focusable[0]
    const last = focusable[focusable.length - 1]
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault()
      last.focus()
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault()
      first.focus()
    }
  }

  // A context from the palette source (a schedule by observer id) or the
  // setup-time "New schedule" command (`{ action: 'new' }`). A schedule is
  // left unapplied until it shows up in `tasks` — the page can mount before
  // the first fetch resolves.
  const appliedContextRef = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    const context = parseCronPanelContext(panelContext.context)
    if (!context) {
      appliedContextRef.current = panelContext.id
      return
    }
    if (context.action === 'new') {
      appliedContextRef.current = panelContext.id
      setView('tasks')
      setReplacementTask(null)
      openInspector({ kind: 'new' })
      return
    }
    if (!tasksFresh) return
    const task = tasks.find((t) => t.observerId === context.observerId)
    if (!task) return // wait for the list to load
    appliedContextRef.current = panelContext.id
    setView('tasks')
    openInspector({ kind: 'task', task })
  }, [panelContext, tasks, tasksFresh, openInspector])

  const counts = countByStatus(tasks, now.getTime())
  const orderedTasks = useMemo(() => {
    const runs = new Map(
      tasks.map((task) => [
        task.observerId,
        nextCronRun(task.expression, now)?.getTime() ??
          Number.POSITIVE_INFINITY,
      ]),
    )
    return [...tasks]
      .filter((task) => matchesFilter(task, statusFilter, now.getTime()))
      .filter((task) =>
        matchesQuery(task, cadenceLabel(task.expression), query),
      )
      .sort(
        byNextRun(
          (task) => runs.get(task.observerId) ?? Number.POSITIVE_INFINITY,
        ),
      )
  }, [tasks, statusFilter, query, now])

  const orderedObservers = useMemo(
    () => observers.filter((observer) => matchesObserverQuery(observer, query)),
    [observers, query],
  )

  const loading = view === 'tasks' ? tasksLoading : observersLoading
  const error = view === 'tasks' ? tasksError : observersError
  const showDetail = inspector !== null
  const detailOnly = narrow && showDetail

  // The page's verbs, for the palette and for the keyboard while this pane
  // has the focus. The keys stay clear of the console's own.
  useEffect(
    () =>
      commands?.register([
        {
          id: 'focus-composer',
          title: 'Focus the schedule composer',
          detail: 'Describe a routine to schedule in plain language',
          keywords: ['compose', 'describe'],
          enabled: () => !detailOnly,
          run: () => composerRef.current?.focus(),
        },
        {
          id: 'new-schedule',
          title: 'New schedule',
          detail: 'Open the manual schedule form',
          keywords: ['create', 'cron', 'add'],
          run: () => {
            setView('tasks')
            setReplacementTask(null)
            openInspector({ kind: 'new' })
          },
        },
        {
          id: 'search',
          title: 'Search schedules',
          detail: 'Filter schedules and system observers by name',
          keywords: ['filter', 'find'],
          run: () => searchRef.current?.focus(),
        },
        {
          id: 'refresh',
          title: 'Refresh',
          detail: 'Reload schedules and system observers',
          keywords: ['reload'],
          run: () => void refreshAll(),
        },
      ]),
    [commands, detailOnly, openInspector, refreshAll],
  )

  const detailBody =
    inspector === null ? null : inspector.kind === 'new' ? (
      <ManualTaskForm
        functions={functions}
        catalogLoading={catalog.loading}
        catalogError={catalog.error}
        retryCatalog={refreshFunctions}
        sending={sending}
        onClose={closeInspector}
        onSubmit={(spec) => void sendManualTask(spec)}
      />
    ) : inspector.kind === 'task' ? (
      <TaskDetail
        key={inspector.task.observerId}
        task={inspector.task}
        writable={tasksFresh && tasks.includes(inspector.task)}
        now={now}
        onReplace={() => requestTaskChange(inspector.task)}
        onRemove={() => void removeTask(inspector.task)}
        onCopyId={() => void copyId(inspector.task.observerId)}
        onOpenConversation={() => openConversation(inspector.task.sessionId)}
      />
    ) : (
      <ObserverDetail observer={inspector.observer} now={now} />
    )

  const detailScroll = (
    <section
      className="cron-ui-detail-scroll"
      ref={inspectorRef}
      onKeyDown={handleInspectorKeyDown}
      aria-label="Schedule details"
      tabIndex={-1}
    >
      {detailBody}
    </section>
  )

  return (
    <PageShell className="cron-ui-shell">
      <PageHeader
        icon={<Clock />}
        title="Cron"
        description="Schedules and system observers"
        actions={
          <div className="cron-ui-header-actions" data-unmount-when-left={sending ? '' : undefined}>
            {((!tasksFresh && taskList.data) || (!observersFresh && observerList.data)) ? (
              <span className="cron-ui-count">{tasksLoading || observersLoading ? 'Updating…' : 'Update failed'}</span>
            ) : null}
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                setView('tasks')
                setReplacementTask(null)
                openInspector({ kind: 'new' })
              }}
            >
              <Plus className={uiClasses.icon} aria-hidden />
              New schedule
            </Button>
          </div>
        }
        onClose={onRequestClose}
      />
      <PageBody side={panelSide}>
        <PageMain className="cron-ui-main">
          {detailOnly ? (
            <section
              className="cron-ui-detail-page"
              aria-label="Schedule details"
            >
              <div className="cron-ui-detail-bar">
                <Button variant="ghost" size="sm" onClick={closeInspector}>
                  <ChevronLeft className={uiClasses.icon} aria-hidden />
                  All schedules
                </Button>
              </div>
              {detailScroll}
            </section>
          ) : (
            <div className="cron-ui-content" ref={layoutRef}>
              <form
                className="cron-ui-composer"
                data-disabled={sending || !model ? '' : undefined}
                onSubmit={(event) => {
                  event.preventDefault()
                  void submitNaturalTask()
                }}
                onPointerDown={(event) => {
                  // The whole card is the field: a press on its padding
                  // focuses the text, never steals focus from a chip.
                  if (event.target === event.currentTarget) {
                    event.preventDefault()
                    composerRef.current?.focus()
                  }
                }}
              >
                <div className="cron-ui-composer-field">
                  <Sparkles
                    className={`${uiClasses.icon} cron-ui-composer-icon`}
                    aria-hidden
                  />
                  <textarea
                    ref={composerRef}
                    className="cron-ui-composer-input"
                    data-autofocus=""
                    rows={1}
                    value={composer}
                    onChange={(event) => setComposer(event.target.value)}
                    onKeyDown={(event) => {
                      if (
                        event.key === 'Enter' &&
                        !event.shiftKey &&
                        !event.nativeEvent.isComposing
                      ) {
                        event.preventDefault()
                        event.currentTarget.form?.requestSubmit()
                      }
                    }}
                    placeholder={
                      replacementTask
                        ? `Describe the replacement for ${replacementTask.label ?? 'this schedule'}`
                        : 'Describe a routine, and when it should run'
                    }
                    aria-label="Describe a routine to schedule"
                    disabled={sending || !model}
                  />
                </div>
                <div className="cron-ui-composer-foot">
                  {composer.trim().length === 0 && !replacementTask ? (
                    <div
                      className="cron-ui-composer-ideas"
                      role="group"
                      aria-label="Example routines"
                    >
                      {ROUTINE_IDEAS.map((idea) => (
                        <button
                          key={idea.label}
                          type="button"
                          className="cron-ui-composer-idea"
                          disabled={sending || !model}
                          onClick={() => {
                            setComposer(idea.request)
                            focusNextFrame(() => {
                              const field = composerRef.current
                              if (!field) return
                              field.focus()
                              field.setSelectionRange(
                                field.value.length,
                                field.value.length,
                              )
                            })
                          }}
                        >
                          {idea.label}
                        </button>
                      ))}
                    </div>
                  ) : (
                    <span className="cron-ui-composer-hint" aria-hidden>
                      Enter to schedule, Shift Enter for a new line
                    </span>
                  )}
                  <Button
                    type="submit"
                    variant="primary"
                    size="sm"
                    disabled={sending || !model || !canReplace || composer.trim().length === 0}
                  >
                    {sending ? 'Scheduling' : 'Schedule'}
                  </Button>
                </div>
              </form>

              {feedback ? (
                <StatusPanel
                  variant={feedback.tone}
                  headline={feedback.message}
                  detail={feedback.detail}
                  action={
                    feedback.sessionId ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() =>
                          feedback.sessionId &&
                          openConversation(feedback.sessionId)
                        }
                      >
                        Open chat
                      </Button>
                    ) : undefined
                  }
                />
              ) : null}

              {model ? null : (
                <StatusPanel
                  variant="info"
                  headline="Choose a model before scheduling"
                  detail="Each schedule runs in a session of its own, which needs a model named up front. Pick one in a chat composer and it is used here too."
                />
              )}

              <ShadcnTabs
                value={view}
                onValueChange={(value) => setView(value as View)}
              >
                {/* One strip: the two lists on the left; finding and
                    refreshing what they show on the right. */}
                <div className="cron-ui-toolbar">
                  <ShadcnTabsList variant="line" activateOnFocus>
                    <ShadcnTabsTrigger value="tasks">
                      Schedules
                      <span className="cron-ui-count">{tasks.length}</span>
                    </ShadcnTabsTrigger>
                    <ShadcnTabsTrigger value="observers">
                      System observers
                      <span className="cron-ui-count">{observers.length}</span>
                    </ShadcnTabsTrigger>
                  </ShadcnTabsList>
                  <div className="cron-ui-toolbar-tools">
                    <SearchField
                      ref={searchRef}
                      className="cron-ui-search"
                      value={query}
                      onChange={setQuery}
                      placeholder="Search schedules"
                      aria-label="Search schedules"
                      autoComplete="off"
                      spellCheck={false}
                    />
                    <IconButton
                      label="Refresh schedules"
                      onClick={() => void refreshAll()}
                      disabled={tasksLoading || observersLoading}
                    >
                      <RefreshCw
                        className={
                          loading
                            ? `${uiClasses.icon} ${uiClasses.spin}`
                            : uiClasses.icon
                        }
                      />
                    </IconButton>
                  </div>
                </div>

                <ShadcnTabsContent value="tasks" className="cron-ui-tab-content">
                  {view === 'tasks' ? (
                    <SegmentedControl
                      aria-label="Filter by status"
                      value={statusFilter}
                      onChange={setStatusFilter}
                      options={[
                        {
                          value: 'all',
                          label: `All ${counts.all}`,
                          icon: false,
                        },
                        {
                          value: 'active',
                          label: `Active ${counts.active}`,
                          icon: false,
                        },
                        {
                          value: 'ending',
                          label: `Ending soon ${counts.ending}`,
                          icon: false,
                        },
                        {
                          value: 'finished',
                          label: `Finished ${counts.finished}`,
                          icon: false,
                        },
                      ]}
                    />
                  ) : null}
                  {error ? (
                    <StatusPanel
                      variant="alert"
                      headline="Could not read schedules"
                      detail={error}
                    />
                  ) : null}
                  {loading && orderedTasks.length === 0 ? (
                    <div className="cron-ui-skeletons">
                      <Skeleton className="cron-ui-skeleton" />
                      <Skeleton className="cron-ui-skeleton" />
                      <Skeleton className="cron-ui-skeleton" />
                    </div>
                  ) : orderedTasks.length === 0 ? (
                    <EmptyState
                      icon={Clock}
                      title={
                        tasks.length === 0
                          ? 'No schedules yet'
                          : 'Nothing matches'
                      }
                      description={
                        tasks.length === 0
                          ? 'Describe a routine above, or write the cron expression yourself.'
                          : 'Change the filter or clear the search to see the rest.'
                      }
                      action={
                        tasks.length === 0
                          ? {
                              label: 'New schedule',
                              onClick: () => {
                                setReplacementTask(null)
                                openInspector({ kind: 'new' })
                              },
                            }
                          : undefined
                      }
                    />
                  ) : narrow ? (
                    <List>
                      {orderedTasks.map((task) => (
                        <TaskListRow
                          key={task.observerId}
                          task={task}
                          now={now}
                          selected={
                            inspector?.kind === 'task' &&
                            inspector.task.observerId === task.observerId
                          }
                          onOpen={() => openInspector({ kind: 'task', task })}
                        />
                      ))}
                    </List>
                  ) : (
                    <TableViewport>
                      <TableFrame>
                        <Table>
                          <TableHeader>
                            <TableRow>
                              <TableHead>Status</TableHead>
                              <TableHead>Schedule</TableHead>
                              <TableHead>Target</TableHead>
                              <TableHead>Cadence</TableHead>
                              <TableHead>Next run</TableHead>
                              <TableHead className="cron-ui-cell-numeric">
                                Runs
                              </TableHead>
                              <TableHead className="cron-ui-cell-actions">
                                <span className="cron-ui-sr">Actions</span>
                              </TableHead>
                            </TableRow>
                          </TableHeader>
                          <TableBody>
                            {orderedTasks.map((task) => (
                              <TaskRow
                                writable={tasksFresh}
                                key={task.observerId}
                                task={task}
                                now={now}
                                selected={
                                  inspector?.kind === 'task' &&
                                  inspector.task.observerId === task.observerId
                                }
                                onOpen={() =>
                                  openInspector({ kind: 'task', task })
                                }
                                onReplace={() => requestTaskChange(task)}
                                onRemove={() => void removeTask(task)}
                                onCopyId={() => void copyId(task.observerId)}
                                onOpenConversation={() =>
                                  openConversation(task.sessionId)
                                }
                              />
                            ))}
                          </TableBody>
                        </Table>
                      </TableFrame>
                    </TableViewport>
                  )}
                </ShadcnTabsContent>

                <ShadcnTabsContent value="observers" className="cron-ui-tab-content">
                  {observersError ? (
                    <StatusPanel
                      variant="alert"
                      headline="Could not read system observers"
                      detail={observersError}
                    />
                  ) : null}
                  {orderedObservers.length === 0 ? (
                    <EmptyState
                      icon={Clock}
                      title="No system observers"
                      description="Workers that schedule their own functions appear here."
                    />
                  ) : narrow ? (
                    <List>
                      {orderedObservers.map((observer) => (
                        <ObserverListRow
                          key={observer.id}
                          observer={observer}
                          now={now}
                          selected={
                            inspector?.kind === 'observer' &&
                            inspector.observer.id === observer.id
                          }
                          onOpen={() =>
                            openInspector({ kind: 'observer', observer })
                          }
                        />
                      ))}
                    </List>
                  ) : (
                    <TableViewport>
                      <TableFrame>
                        <Table>
                          <TableHeader>
                            <TableRow>
                              <TableHead>Status</TableHead>
                              <TableHead>Owner</TableHead>
                              <TableHead>Function</TableHead>
                              <TableHead>Cadence</TableHead>
                              <TableHead>Next run</TableHead>
                              <TableHead className="cron-ui-cell-numeric">
                                Runs
                              </TableHead>
                              <TableHead className="cron-ui-cell-actions">
                                <span className="cron-ui-sr">Actions</span>
                              </TableHead>
                            </TableRow>
                          </TableHeader>
                          <TableBody>
                            {orderedObservers.map((observer) => (
                              <ObserverRow
                                key={observer.id}
                                observer={observer}
                                now={now}
                                selected={
                                  inspector?.kind === 'observer' &&
                                  inspector.observer.id === observer.id
                                }
                                onOpen={() =>
                                  openInspector({ kind: 'observer', observer })
                                }
                              />
                            ))}
                          </TableBody>
                        </Table>
                      </TableFrame>
                    </TableViewport>
                  )}
                </ShadcnTabsContent>
              </ShadcnTabs>
            </div>
          )}
        </PageMain>
        {showDetail && !narrow ? (
          <PageSidebar width={380} aria-label="Schedule details">
            <div className="cron-ui-detail-bar">
              <Eyebrow>
                {inspector?.kind === 'new'
                  ? 'New schedule'
                  : inspector?.kind === 'task'
                    ? 'Schedule'
                    : 'System observer'}
              </Eyebrow>
              <IconButton label="Close details" onClick={closeInspector}>
                <X className={uiClasses.icon} aria-hidden />
              </IconButton>
            </div>
            {detailScroll}
          </PageSidebar>
        ) : null}
      </PageBody>
    </PageShell>
  )
}
