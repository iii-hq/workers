import { errorMessage } from '@iii-dev/console-ui/format'
import {
  useContainerNarrow,
  usePaneState,
  useWorkerLive,
} from '@iii-dev/console-ui/hooks'
import {
  Boxes,
  Check,
  ChevronLeft,
  CircleAlert,
  Layers,
  Plus,
  X,
} from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { LiveBadge } from '@/components/ui/LiveBadge'
import { LiveRegion } from '@/components/ui/LiveRegion'
import {
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
} from '@/components/ui/PageChrome'
import { PageSidebar } from '@/components/ui/PageSidebar'
import { Skeleton } from '@/components/ui/Skeleton'
import type { LiveAnnouncement } from '@/hooks/use-live-announcer'
import { getDefaultBackend } from '@/lib/backend'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { cn } from '@/lib/utils'
import type {
  ExtensionIii,
  PageCommandsApi,
  PanelSide,
} from '@/types/injectable-ui'
import { AddWorkerDialog } from './add-worker'
import {
  type ConfirmOptions,
  Empty,
  Notice,
  useConfirm,
} from './components/kit'
import { PROJECT, WorkerSidebar } from './components/WorkerSidebar'
import {
  type Accepted,
  composeApi,
  type MutationOutcome,
  type OperationSnapshot,
  type PackageVersion,
  type Snapshot,
} from './compose-api'
import {
  type ContainerSettingsState,
  ContainerView,
  WorkerView,
} from './container'
import { followOperation } from './follow-operation'
import {
  interruptionSentences,
  mayLose,
  readInterruptions,
  workersOf,
  worthWaiting,
} from './interruptions'
import {
  groupContainers,
  hasSettingsChanges,
  isCurrent,
  outdatedVersion,
  selectedVersion,
} from './model'
import { takePendingWorkerSearch } from './pending-selection'
import { ProjectView } from './project'
import { useWhenDone } from './WhenDoneLine'
import { type Change, pins } from './when-done'
import './workers.css'

interface WorkersProps {
  /** Close the hosting pane — the header's standard ✕ when present. */
  onRequestClose?: () => void
  /** The pane's command registrar: the page's verbs and keys. */
  commands?: PageCommandsApi
  panelSide?: PanelSide
  tabId?: string
  paneId?: string
  /** Report unsaved settings so closing the pane asks first. */
  setDirty?: (dirty: boolean | string) => void
}

const SURFACE = 'wk-surface font-inter'

export type Activity = {
  label: string
  state: 'running' | 'succeeded' | 'failed'
  operationId?: string
  snapshot?: OperationSnapshot
  detail?: string
  localResult?: boolean
  settingsWorker?: string
  resultHeadline?: string
}

/** Everything a view needs to change the project and follow the result. */
export type Actions = {
  busy: boolean
  /** A daemon operation that answers once it is done (up, down, restart). */
  run: (label: string, call: () => Promise<MutationOutcome>) => Promise<boolean>
  /**
   * An operation the daemon accepts and runs in the background (add, update,
   * remove, edit), followed by its pushed progress. `start` must submit it
   * under `operationId`: its progress is bound before it is submitted.
   * A caller handling failure locally owns the detailed result; project
   * activity keeps a concise notice instead of duplicating that result.
   */
  track: (
    label: string,
    start: (operationId: string) => Promise<Accepted>,
    onFailure?: (detail: string | undefined) => void,
    settingsWorker?: string,
  ) => Promise<boolean>
  confirm: ReturnType<typeof useConfirm>['confirm']
  /**
   * `confirm` for an action that stops or restarts `containers`: it also says
   * which chats and commands that interrupts now. `onlyIfLost` asks only when
   * something is lost by it, or could be, and else agrees at once. While it
   * looks the page is busy, so a second click does nothing.
   */
  confirmRestart: (
    options: ConfirmOptions,
    what: {
      containers: string[]
      stop?: boolean
      onlyIfLost?: boolean
      later?: Change
    },
  ) => Promise<boolean>
  /** Declared containers that are stopped or failed: an add or remove starts them. */
  idle: string[]
  /** Every container of the project. */
  everyone: string[]
}

function progressDetail(
  snapshot: OperationSnapshot | undefined,
): string | undefined {
  if (!snapshot) return 'Waiting for the daemon to accept it'
  const detail = snapshot.last_event?.detail ?? snapshot.phase
  return snapshot.total > 1
    ? `${detail} · ${snapshot.completed} of ${snapshot.total}`
    : detail
}

function completedActivity(label: string) {
  const verbs: Record<string, string> = {
    Saving: 'Saved',
    Restarting: 'Restarted',
    Starting: 'Started',
    Stopping: 'Stopped',
    Updating: 'Updated',
    Removing: 'Removed',
    Adding: 'Added',
  }
  return label.replace(/^\w+/, (verb) => verbs[verb] ?? verb)
}

/** The console's Workers screen: every worker the compose daemon runs or the engine sees. */
export function Workers(props: WorkersProps) {
  const real = getDefaultBackend().id === 'real'
  const [client, setClient] = useState<IiiClient | null>(null)
  useEffect(() => {
    if (!real) return
    let cancelled = false
    void getIiiClient().then((next) => !cancelled && setClient(next))
    return () => {
      cancelled = true
    }
  }, [real])
  if (!real) {
    return (
      <PageShell className={SURFACE} aria-label="workers">
        <PageHeader
          className="wk-header"
          icon={<Layers />}
          title="Workers"
          onClose={props.onRequestClose}
        />
        <Empty
          icon={Boxes}
          title="No live workers here"
          description="Workers are listed when the console is connected to an engine."
        />
      </PageShell>
    )
  }
  if (!client) {
    return (
      <PageShell className={SURFACE} aria-label="workers">
        <PageHeader
          className="wk-header"
          icon={<Layers />}
          title="Workers"
          onClose={props.onRequestClose}
        />
        <div
          className="wk-skeletons"
          role="status"
          aria-busy="true"
          aria-label="Connecting"
        >
          <Skeleton className="wk-skeleton-block" />
        </div>
      </PageShell>
    )
  }
  return <WorkersPage iii={client} {...props} />
}

function WorkersPage({
  iii,
  onRequestClose,
  panelSide = 'left',
  paneId,
  tabId,
  commands,
  setDirty,
}: WorkersProps & { iii: ExtensionIii }) {
  const fileRef = useRef<string | undefined>(undefined)
  const api = useMemo(() => composeApi(iii, () => fileRef.current), [iii])
  const live = useWorkerLive<Snapshot>({
    iii,
    sources: ['ade::compose::on-changed'],
    handlerId: 'iii::console::workers::changed',
    fetch: api.snapshot,
  })
  const data = live.data
  if (data?.status.file) fileRef.current = data.status.file

  const [selection, setSelection] = usePaneState<string>(
    `workers:selection:${paneId || tabId}`,
    PROJECT,
  )
  const [drilled, setDrilled] = useState(false)
  const [query, setQuery] = useState('')
  const [adding, setAdding] = useState(false)
  // Draft credentials stay in memory, scoped to this pane and worker.
  const [settingsByWorker, setSettingsByWorker] = useState(
    () => new Map<string, ContainerSettingsState>(),
  )
  const [activity, setActivity] = useState<Activity | null>(null)
  const [announcement, setAnnouncement] = useState<LiveAnnouncement | null>(
    null,
  )
  const { confirm, dialog } = useConfirm()
  const { line, start } = useWhenDone(iii)
  const { ref: bodyRef, narrow } = useContainerNarrow({ below: 840 })
  const filterRef = useRef<HTMLInputElement>(null)
  const listRef = useRef<HTMLElement>(null)
  const alive = useRef(true)
  // What a stop or restart would interrupt is being read.
  const lookingNow = useRef(false)
  const [looking, setLooking] = useState(false)
  const dirtyWorkers = [...settingsByWorker]
    .filter(([, settings]) => {
      const baseline = settings.submittedEntry ?? settings.entry
      return baseline && settings.draft
        ? hasSettingsChanges(baseline, settings.draft)
        : false
    })
    .map(([name]) => name)
  const awaitingVerificationWorkers = [...settingsByWorker]
    .filter(([, settings]) => !!settings.submittedEntry)
    .map(([name]) => name)
  const dirtyLabel = dirtyWorkers.length
    ? `Unsaved settings: ${dirtyWorkers.join(', ')}`
    : false
  useEffect(() => {
    setDirty?.(dirtyLabel)
  }, [dirtyLabel, setDirty])
  useEffect(() => () => setDirty?.(false), [setDirty])
  // Operations this page follows: leaving it unbinds their progress.
  const following = useRef(new Set<AbortController>())
  useEffect(() => {
    alive.current = true
    const followed = following.current
    return () => {
      alive.current = false
      for (const controller of followed) controller.abort()
      followed.clear()
    }
  }, [])

  const announce = useCallback(
    (text: string, urgency: 'polite' | 'assertive' = 'polite') => {
      setAnnouncement((prev) => ({ seq: (prev?.seq ?? 0) + 1, text, urgency }))
    },
    [],
  )

  const select = useCallback(
    (name: string) => {
      setSelection(name)
      setDrilled(true)
    },
    [setSelection],
  )

  const finish = useCallback(
    (next: Activity) => {
      if (!alive.current) return
      setActivity(next)
      announce(
        next.state === 'failed'
          ? next.localResult
            ? `The settings operation${next.settingsWorker ? ` for ${next.settingsWorker}` : ''} ended with an error. Check the worker's Settings result.`
            : `${next.label} failed`
          : completedActivity(next.label),
        next.state === 'failed' ? 'assertive' : 'polite',
      )
      live.refresh()
    },
    [announce, live],
  )

  const busy =
    looking ||
    activity?.state === 'running' ||
    [...settingsByWorker.values()].some((settings) => settings.saving)
  const idle = useMemo(
    () =>
      (data?.status.containers ?? [])
        .filter((c) => c.state === 'stopped' || c.state === 'failed')
        .map((c) => c.container),
    [data?.status.containers],
  )

  const everyone = useMemo(
    () => (data?.status.containers ?? []).map((c) => c.container),
    [data?.status.containers],
  )
  const project = useMemo(
    () => data?.project?.containers ?? [],
    [data?.project?.containers],
  )

  const actions: Actions = useMemo(
    () => ({
      busy,
      confirm,
      idle,
      everyone,
      async confirmRestart(
        options,
        { containers: names, stop = false, onlyIfLost, later },
      ) {
        if (lookingNow.current) return false
        lookingNow.current = true
        setLooking(true)
        const found = await readInterruptions(
          iii,
          workersOf(names, project),
          stop,
        )
        lookingNow.current = false
        if (!alive.current) return false
        setLooking(false)
        if (onlyIfLost && !mayLose(found)) return true
        const sentences = interruptionSentences(found, stop)
        if (later && start && worthWaiting(found)) {
          const versions = pins(later)
          if (versions)
            sentences.push(
              `“When they're done” installs exactly ${versions} and stays on that until the next update.`,
            )
          options = { ...options, whenDone: () => start(later) }
        }
        return confirm(
          sentences.length
            ? {
                ...options,
                description: (
                  <>
                    {options.description}
                    {sentences.map((sentence) => (
                      <span
                        key={sentence}
                        className="mt-2 block text-foreground"
                      >
                        {sentence}
                      </span>
                    ))}
                  </>
                ),
              }
            : options,
        )
      },
      async run(label, call) {
        setActivity({ label, state: 'running' })
        try {
          const outcome = await call()
          const failed = outcome.status === 'failed'
          finish({
            label,
            state: failed ? 'failed' : 'succeeded',
            detail: outcome.error?.message,
          })
          return !failed
        } catch (cause) {
          finish({ label, state: 'failed', detail: errorMessage(cause) })
          return false
        }
      },
      async track(label, start, onFailure, settingsWorker) {
        setActivity({ label, state: 'running' })
        const controller = new AbortController()
        following.current.add(controller)
        try {
          // Pushed progress, bound before the mutation is submitted.
          const snapshot = await followOperation({
            iii,
            start,
            read: api.operation,
            signal: controller.signal,
            onProgress: (progress, operationId) => {
              if (alive.current)
                setActivity({
                  label,
                  state: 'running',
                  operationId,
                  snapshot: progress,
                })
            },
          })
          if (snapshot === null || !alive.current) return false
          const ok = snapshot.status === 'succeeded'
          const detail = ok ? undefined : snapshot.last_event?.detail
          finish({
            label:
              snapshot.status === 'cancelled' ? `${label} (cancelled)` : label,
            state: ok ? 'succeeded' : 'failed',
            operationId: snapshot.operation_id,
            snapshot,
            detail,
            localResult: !!onFailure,
            settingsWorker,
          })
          if (!ok) onFailure?.(detail)
          return ok
        } catch (cause) {
          const detail = errorMessage(cause)
          finish({
            label,
            state: 'failed',
            detail,
            localResult: !!onFailure,
            settingsWorker,
          })
          onFailure?.(detail)
          return false
        } finally {
          following.current.delete(controller)
        }
      },
    }),
    [api, busy, confirm, project, everyone, finish, idle, iii, start],
  )

  const settingsResultHeadline =
    activity?.resultHeadline ??
    (activity?.state === 'failed' &&
    activity.localResult &&
    activity.settingsWorker
      ? settingsByWorker.get(activity.settingsWorker)?.notice?.headline
      : undefined)
  const settingsAttention = settingsResultHeadline
    ? `${activity?.settingsWorker}: ${settingsResultHeadline}. See the worker's Settings result.`
    : `The settings operation${activity?.settingsWorker ? ` for ${activity.settingsWorker}` : ''} ended with an error. See the worker's Settings result.`
  useEffect(() => {
    if (!activity || activity.resultHeadline || !settingsResultHeadline) return
    setActivity((current) =>
      current === activity
        ? { ...current, resultHeadline: settingsResultHeadline }
        : current,
    )
    announce(settingsAttention, 'assertive')
  }, [activity, announce, settingsAttention, settingsResultHeadline])

  const declared = useMemo(
    () => new Map((data?.project?.containers ?? []).map((c) => [c.name, c])),
    [data],
  )
  const containers = data?.status.containers ?? []
  const workers = data?.workers ?? []
  const groups = useMemo(
    () => groupContainers(containers, declared, '', workers),
    [containers, declared, workers],
  )
  const selected =
    selection === PROJECT
      ? null
      : (containers.find((c) => c.container === selection) ?? null)
  const outside =
    selection === PROJECT || selected
      ? null
      : (workers.find(
          (w) => w.name === selection && w.managementKind !== 'compose',
        ) ?? null)
  const ready = containers.filter((c) => c.state === 'ready').length
  const failing = containers.filter((c) => c.state === 'failed').length
  const outsideCount = workers.filter(
    (w) => w.managementKind !== 'compose',
  ).length

  // A worker that went away (removed, disconnected, another file) falls back
  // to the project. One this page has not seen yet (just added, the snapshot
  // still on its way) keeps the selection; so does nothing on the first
  // snapshot, which only drops a selection remembered from an earlier visit.
  const seen = useRef<Set<string> | null>(null)
  useEffect(() => {
    if (!data) return
    const present = new Set([
      ...containers.map((c) => c.container),
      ...workers.map((w) => w.name),
    ])
    const before = seen.current
    seen.current = present
    if (selection === PROJECT || present.has(selection)) return
    if (before === null || before.has(selection)) setSelection(PROJECT)
  }, [data, containers, workers, selection, setSelection])

  // The palette opens this screen on the worker it picked: select it when it
  // is here, otherwise filter the list by what was asked for.
  const [pending, setPending] = useState(takePendingWorkerSearch)
  useEffect(() => {
    if (!pending || !data) return
    setPending(null)
    if (
      data.workers.some((w) => w.name === pending) ||
      containers.some((c) => c.container === pending)
    )
      select(pending)
    else setQuery(pending)
  }, [pending, data, containers, select])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'refresh',
          title: 'Refresh workers',
          detail: 'Read the compose project and the engine again',
          keywords: ['reload', 'fleet'],
          run: live.refresh,
        },
        {
          id: 'add',
          title: 'Add worker',
          detail: 'Declare one from the registry or a local directory',
          keywords: ['compose', 'install', 'registry'],
          run: () => setAdding(true),
        },
        {
          id: 'project',
          title: 'Compose project',
          detail: 'Start order, package updates, compose file and daemon',
          keywords: ['compose', 'daemon', 'updates'],
          run: () => select(PROJECT),
        },
        {
          id: 'filter',
          title: 'Filter workers',
          keywords: ['search', 'find'],
          run: () => {
            setDrilled(false)
            window.requestAnimationFrame(() => filterRef.current?.focus())
          },
        },
      ]),
    [commands, live.refresh, select],
  )

  const latest = useLatest(api, data)
  const engineWorkers = useMemo(
    () =>
      new Set(
        (data?.workers ?? [])
          .filter((w) => w.managementKind === 'internal')
          .map((w) => w.name),
      ),
    [data?.workers],
  )
  const updates = containers.filter((c) => latest.outdated(c.container)).length
  const showMain = !narrow || drilled
  const showSide = !narrow || !drilled
  const listLoaded = !!data
  useEffect(() => {
    if (
      !listLoaded ||
      !showSide ||
      (query &&
        selection !== PROJECT &&
        !selection.toLowerCase().includes(query.trim().toLowerCase()))
    )
      return
    const frame = window.requestAnimationFrame(() => {
      listRef.current
        ?.querySelector<HTMLElement>('[aria-current="page"]')
        ?.scrollIntoView({ block: 'nearest' })
    })
    return () => window.cancelAnimationFrame(frame)
  }, [selection, showSide, query, listLoaded])

  const sidebar = (
    <PageSidebar
      label="Workers"
      side={panelSide}
      narrow={narrow}
      collapsible
      resizable
      storageKey="workers:list"
      defaultWidth={288}
      minWidth={220}
      maxWidth={420}
      className="wk-sidebar"
      header={
        <span className="flex min-w-0 flex-1 items-center gap-2">
          <span className="truncate font-inter text-body font-medium text-foreground">
            Workers
          </span>
          {data ? (
            <span className="font-inter text-xs tabular-nums text-muted-foreground">
              {containers.length + outsideCount}
            </span>
          ) : null}
        </span>
      }
    >
      <WorkerSidebar
        loaded={!!data}
        composed={!!data?.composed}
        groups={groups}
        query={query}
        onQueryChange={setQuery}
        selection={selection}
        onSelect={select}
        project={{
          ready,
          total: containers.length,
          updates,
          failing,
        }}
        flags={(name) => ({
          update: latest.outdated(name),
          dirty: dirtyWorkers.includes(name),
          awaiting: awaitingVerificationWorkers.includes(name),
        })}
        filterRef={filterRef}
        listRef={listRef}
      />
    </PageSidebar>
  )

  return (
    <PageShell className={cn('wk-shell', SURFACE)} aria-label="workers">
      <PageHeader
        className="wk-header"
        icon={<Layers />}
        title="Workers"
        description={
          data?.status.namespace ? (
            <span className="wk-chip">{data.status.namespace}</span>
          ) : undefined
        }
        actions={
          <>
            <LiveBadge
              live={live.live}
              error={Boolean(live.error)}
              label={live.error ? 'Daemon unreachable' : undefined}
              className="mr-1"
            />
            <Button
              variant="secondary"
              size="default"
              className="wk-add-worker wk-press"
              // Named here: in a narrow pane the label folds to the +.
              aria-label="Add worker"
              onClick={() => setAdding(true)}
            >
              <Plus data-icon="inline-start" />
              <span className="wk-add-worker-label">Add worker</span>
            </Button>
          </>
        }
        onClose={onRequestClose}
      />
      {line}
      <div ref={bodyRef} className="wk-body">
        <PageBody side={panelSide}>
          {showSide ? sidebar : null}
          {showMain ? (
            <PageMain className="wk-main">
              {narrow ? (
                <Button
                  variant="ghost"
                  className="wk-back wk-press"
                  onClick={() => setDrilled(false)}
                >
                  <ChevronLeft data-icon="inline-start" />
                  Workers
                </Button>
              ) : null}
              {data && !data.composed ? (
                <Notice
                  variant="info"
                  headline="No compose daemon answered"
                  detail="Only the workers connected to the engine are listed. Start one with iii compose in the project directory."
                />
              ) : null}
              {live.error ? (
                <Notice
                  variant="warn"
                  headline="Workers are unavailable"
                  detail={live.error}
                  action={
                    <Button
                      variant="outline"
                      className="wk-press"
                      onClick={live.refresh}
                    >
                      Retry
                    </Button>
                  }
                />
              ) : null}
              {activity?.state === 'succeeded' ||
              (activity?.state === 'failed' && activity.localResult) ? (
                <div className="wk-activity-complete">
                  {activity.state === 'succeeded' ? (
                    <Check aria-hidden className="size-4" />
                  ) : (
                    <CircleAlert aria-hidden className="size-4 wk-alert-text" />
                  )}
                  <span>
                    {activity.state === 'succeeded'
                      ? `Project activity: ${completedActivity(activity.label)}`
                      : settingsAttention}
                  </span>
                  <IconButton
                    label={
                      activity.state === 'succeeded'
                        ? 'Dismiss completed activity'
                        : 'Dismiss activity notice'
                    }
                    variant="ghost"
                    onClick={() => setActivity(null)}
                  >
                    <X />
                  </IconButton>
                </div>
              ) : activity ? (
                <Notice
                  variant={
                    activity.state === 'running'
                      ? 'info'
                      : activity.state === 'failed'
                        ? 'alert'
                        : 'success'
                  }
                  headline={
                    activity.state === 'running'
                      ? `${activity.label}…`
                      : activity.state === 'failed'
                        ? `${activity.label} failed`
                        : `${activity.label} done`
                  }
                  detail={
                    activity.state === 'running'
                      ? progressDetail(activity.snapshot)
                      : activity.detail
                  }
                  action={
                    activity.state === 'running' ? (
                      activity.operationId ? (
                        <Button
                          variant="ghost"
                          className="wk-press"
                          onClick={() =>
                            void api.cancel(activity.operationId as string)
                          }
                        >
                          Cancel
                        </Button>
                      ) : undefined
                    ) : (
                      <IconButton
                        label="Dismiss"
                        variant="ghost"
                        onClick={() => setActivity(null)}
                      >
                        <X />
                      </IconButton>
                    )
                  }
                />
              ) : null}
              {!data ? (
                <div
                  className="wk-skeletons"
                  role="status"
                  aria-busy="true"
                  aria-label="Loading"
                >
                  <Skeleton className="wk-skeleton-title" />
                  <Skeleton className="wk-skeleton-block" />
                </div>
              ) : selected ? (
                <ContainerView
                  key={selected.container}
                  api={api}
                  actions={actions}
                  container={selected}
                  declared={declared.get(selected.container) ?? null}
                  project={data.project}
                  status={data.status}
                  newer={latest.outdated(selected.container)}
                  onSelect={select}
                  onRemoved={() => {
                    setSettingsByWorker((previous) => {
                      const next = new Map(previous)
                      next.delete(selected.container)
                      return next
                    })
                    select(PROJECT)
                  }}
                  settings={settingsByWorker.get(selected.container)}
                  onSettingsChange={(next) =>
                    setSettingsByWorker((previous) => {
                      const updated = new Map(previous)
                      const current: ContainerSettingsState = previous.get(
                        selected.container,
                      ) ?? { tab: 'log', entry: null, draft: null }
                      updated.set(selected.container, {
                        ...current,
                        ...(typeof next === 'function' ? next(current) : next),
                      })
                      return updated
                    })
                  }
                  commands={commands}
                  connected={workers.some(
                    (w) =>
                      w.name === selected.container && w.status === 'connected',
                  )}
                />
              ) : outside ? (
                <WorkerView key={outside.name} worker={outside} />
              ) : data.composed ? (
                <ProjectView
                  api={api}
                  actions={actions}
                  snapshot={data}
                  latest={latest}
                  onSelect={select}
                />
              ) : (
                <Empty
                  icon={Boxes}
                  title="Pick a worker"
                  description="Its functions and observers show here."
                />
              )}
            </PageMain>
          ) : null}
        </PageBody>
      </div>
      <AddWorkerDialog
        open={adding}
        onOpenChange={setAdding}
        api={api}
        actions={actions}
        project={data?.project ?? null}
        engine={engineWorkers}
        onAdded={(name) => select(name)}
      />
      {dialog}
      <LiveRegion announcement={announcement} />
    </PageShell>
  )
}

export type Latest = {
  /** What a package container's selector picks today, once the registry answers. */
  of: (container: string) => string | null
  /** That version when what runs is behind it (see `outdatedVersion`). */
  outdated: (container: string) => string | null
  /** Whether what runs is known to be what its selector picks today. */
  current: (container: string) => boolean
}

/** Registry versions for every declared package, fetched once per set of packages. */
function useLatest(
  api: ReturnType<typeof composeApi>,
  data: Snapshot | null,
): Latest {
  const packages = (data?.project?.containers ?? []).filter(
    (c) => c.source === 'package',
  )
  const key = packages.map((c) => c.name).join(',')
  const [versions, setVersions] = useState<Record<string, PackageVersion[]>>({})
  useEffect(() => {
    if (!key) return
    let cancelled = false
    void Promise.allSettled(
      key.split(',').map((name) => api.versions(name)),
    ).then((results) => {
      if (cancelled) return
      const next: Record<string, PackageVersion[]> = {}
      for (const result of results) {
        if (result.status === 'fulfilled')
          next[result.value.container] = result.value.versions
      }
      setVersions(next)
    })
    return () => {
      cancelled = true
    }
  }, [api, key])
  const declared = new Map(packages.map((c) => [c.name, c]))
  return {
    of: (container) => {
      const c = declared.get(container)
      const listed = versions[container]
      return c && listed ? selectedVersion(c.version, listed) : null
    },
    outdated: (container) => {
      const c = declared.get(container)
      const listed = versions[container]
      return c && listed ? outdatedVersion(c, listed) : null
    },
    current: (container) => {
      const c = declared.get(container)
      const listed = versions[container]
      return !!c && !!listed && isCurrent(c, listed)
    },
  }
}
