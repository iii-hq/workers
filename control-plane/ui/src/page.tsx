import {
  Badge,
  Button,
  EmptyState,
  type Host,
  LiveBadge,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  SegmentedControl,
  StatusBar,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import { Activity, RefreshCw } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ActivityDetailPage } from './detail'
import { useMachine, useWork } from './live'
import { useIsPhone } from './media'
import { isCatchingUp, isUnresponsive, queueEntries, stripView, summaryLine, workViewState } from './model'
import { QueueCard, type QueueHandlers } from './queue'
import { PreviewHost } from './preview'
import { MachineStrip } from './strip'
import type { ActivitySummary, PreviewRequest } from './types'
import { MapDrawing } from './ui'
import { SharingView } from './sharing'
import type { HistoryFilters } from './board-data'
import { HistoryView, PoliciesView, RecentlyResolved, ResourcesView } from './views'
import { WorkError, WorkSkeleton, WorkView, type WorkMode } from './work'

export const PAGE_ID = 'control-plane'
export const DETAIL_PAGE_ID = 'control-plane-activity'
const DESCRIPTION = "What's running on this machine, and what needs you."

const VIEWS = ['work', 'attention', 'resources', 'history', 'policies', 'sharing'] as const
export type ViewId = (typeof VIEWS)[number]

function isView(value: unknown): value is ViewId {
  return typeof value === 'string' && (VIEWS as readonly string[]).includes(value)
}

/** Opens one activity as its own pane; a console without panels shows it in this one. */
export function openActivity(host: Host, activityId: string): boolean {
  if (!host.panels?.open) return false
  host.panels.open({ pageId: DETAIL_PAGE_ID, context: { activity_id: activityId } })
  return true
}

function openView(host: Host, view: ViewId) {
  host.panels?.open({ pageId: PAGE_ID, context: { view } })
}

export function ActivityPage({ host, ...pane }: { host: Host } & PageRenderProps) {
  const paneKey = pane.paneId || pane.tabId || 'main'
  const [view, setView] = usePaneState<ViewId>(`control-plane:view:${paneKey}`, 'work')
  const [mode, setMode] = usePaneState<WorkMode>(`control-plane:mode:${paneKey}`, 'map')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [historyFilters, setHistoryFilters] = useState<HistoryFilters>({ project: 'all', kind: 'all', origin: 'any' })
  const [inline, setInline] = useState<string | null>(null)
  const [request, setRequest] = useState<PreviewRequest | null>(null)
  const segRow = useRef<HTMLDivElement>(null)
  // On a phone the tabs scroll: keep the chosen one in sight.
  useEffect(() => {
    segRow.current?.querySelector('[aria-pressed="true"], [aria-selected="true"], [aria-checked="true"]')?.scrollIntoView({ block: 'nearest', inline: 'center' })
  }, [view])
  const work = useWork(host)
  const machine = useMachine(host)

  const context = pane.panelContext?.context as { view?: unknown } | undefined
  useEffect(() => {
    if (isView(context?.view)) {
      setView(context.view)
      setInline(null)
    }
  }, [context, pane.panelContext?.id, setView])

  const snapshot = work.data
  const active = snapshot?.active ?? []
  const load = {
    loaded: snapshot != null,
    error: work.error,
    activeCount: active.length,
    completedCount: snapshot?.completed.length ?? 0,
    status: snapshot?.status.state ?? null,
  }
  const state = workViewState(load)
  const unresponsive = isUnresponsive(load)
  const phone = useIsPhone()
  const known = useMemo(() => new Map<string, ActivitySummary>(active.map((a) => [a.id, a])), [active])
  const strip = stripView(machine.summary, active, unresponsive)

  const onOpen = useCallback(
    (id: string) => {
      // The sheet of a phone would stay over the pane that just opened.
      if (phone) setSelectedId(null)
      if (!openActivity(host, id)) setInline(id)
    },
    [host, phone],
  )
  const handlers: QueueHandlers = {
    host,
    onInspect: onOpen,
    onResources: () => setView('resources'),
    onPreview: setRequest,
    onChanged: work.refresh,
  }
  const actions = { onOpen, onPreview: setRequest }
  const attentionCount = snapshot?.openAttention || snapshot?.attention.length || 0

  if (inline) {
    return (
      <ActivityDetailPage
        host={host}
        key={inline}
        activityId={inline}
        onBack={() => setInline(null)}
        onOpen={setInline}
        onNavigate={(next) => {
          setInline(null)
          setView(next)
        }}
        pane={pane}
      />
    )
  }

  let body: React.ReactNode
  if (view !== 'work') {
    if (view === 'attention') {
      const all = queueEntries(snapshot?.attention ?? [], active, 500).shown
      const critical = all.filter((e) => e.item.severity === 'critical').length
      body = (
        <div className="cp-ui-col">
          {all.length === 0 ? (
            <EmptyState
              icon={Activity}
              title="Nothing needs you."
              description="Approvals, questions and failures show up here when an agent or a workflow needs a person."
              action={{ label: 'Open Work', onClick: () => setView('work') }}
              compact
            />
          ) : (
            <>
              <span className="cp-ui-meta">
                {all.length} need you{critical > 0 ? ` · ${critical} critical` : ''}
              </span>
              <div className="cp-ui-q is-all" role="list" aria-label="Needs you">
                {all.map((entry, i) => (
                  <QueueCard key={entry.item.id} entry={entry} big={i === 0 && entry.tone === 'fail'} handlers={handlers} />
                ))}
              </div>
            </>
          )}
          <RecentlyResolved host={host} />
        </div>
      )
    } else if (view === 'resources') {
      body = (
        <ResourcesView
          host={host}
          active={active}
          projects={snapshot?.projects ?? []}
          onOpen={onOpen}
          onStop={(a) => setRequest({ action: 'stop', target: { activity_id: a.id }, title: a.name })}
        />
      )
    } else if (view === 'history') {
      body = <HistoryView host={host} projects={snapshot?.projects ?? []} onOpen={onOpen} filters={historyFilters} onFilters={setHistoryFilters} />
    } else if (view === 'policies') {
      body = <PoliciesView host={host} projects={snapshot?.projects ?? []} />
    } else {
      body = <SharingView host={host} active={active} />
    }
  } else if (state === 'loading') body = <WorkSkeleton />
  else if (state === 'error') body = <WorkError message={work.error ?? ''} onRetry={work.refresh} />
  else if (snapshot) {
    body = (
      <>
        <WorkView
          host={host}
          snapshot={snapshot}
          mode={mode}
          onMode={setMode}
          selectedId={selectedId}
          onSelect={setSelectedId}
          actions={actions}
          handlers={handlers}
          onOpenAttention={() => setView('attention')}
          dim={unresponsive}
        />
        {unresponsive && (
          <div className="cp-ui-over">
            <div className="cp-ui-card" role="alert">
              <MapDrawing kind="broken" />
              <StatusPanel
                variant="alert"
                headline="The control plane isn't responding"
                detail="Your work keeps running."
                action={
                  <Button size="sm" variant="secondary" onClick={work.refresh}>
                    <RefreshCw size={16} />
                    Retry
                  </Button>
                }
              />
            </div>
          </div>
        )}
      </>
    )
  }

  const statusText = unresponsive
    ? snapshot
      ? `Last answer ${formatRelative(snapshot.at)} ago`
      : 'Waiting for the control plane'
    : isCatchingUp(load.status)
      ? 'Catching up with what happened while the control plane was stopped'
      : state === 'loading'
        ? "Loading what's running on this machine…"
        : summaryLine(active)

  return (
    <PageShell>
      <PageHeader
        icon={<Activity />}
        title="Activity"
        description={DESCRIPTION}
        onClose={pane.onRequestClose}
        actions={<LiveBadge live={work.live && !unresponsive} error={unresponsive} />}
      />
      <MachineStrip view={strip} cpu={machine.cpu} loading={machine.summary == null && !unresponsive && work.loading} />
      <PageBody side={pane.panelSide}>
        <PageMain>
          <div className="cp-ui-pane">
            <div className="cp-ui-segrow" ref={segRow}>
              <SegmentedControl<ViewId>
                aria-label="View"
                variant="tabs"
                value={view}
                onChange={setView}
                options={VIEWS.map((v) => ({
                  value: v,
                  icon: false as const,
                  label:
                    v === 'attention' ? (
                      <>
                        Attention {attentionCount > 0 && <span className="cp-ui-tabn"><Badge variant="warn">{attentionCount}</Badge></span>}
                      </>
                    ) : (
                      v.charAt(0).toUpperCase() + v.slice(1)
                    ),
                }))}
              />
            </div>
            {body}
          </div>
          <StatusBar>
            {!unresponsive && state !== 'loading' && <StatusDot tone="accent" pulse />}
            <span>{statusText}</span>
          </StatusBar>
        </PageMain>
      </PageBody>
      <PreviewHost
        host={host}
        request={request}
        known={known}
        projects={snapshot?.projects ?? []}
        onClose={() => setRequest(null)}
        onSettled={work.refresh}
        onOpenHistory={() => setView('history')}
        onOpenPolicies={() => setView('policies')}
        onOpenAttention={() => setView('attention')}
      />
    </PageShell>
  )
}

/** The activity pane: one activity, opened from the page or from a node. */
export function ActivityPane({ host, ...pane }: { host: Host } & PageRenderProps) {
  const key = `control-plane:activity:${pane.paneId || pane.tabId || 'main'}`
  const [stored, setStored] = usePaneState<string | null>(key, null)
  const fromContext = (pane.panelContext?.context as { activity_id?: unknown } | undefined)?.activity_id
  const contextId = typeof fromContext === 'string' ? fromContext : null
  useEffect(() => {
    if (contextId) setStored(contextId)
  }, [contextId, setStored])
  const id = contextId ?? stored
  return (
    <ActivityDetailPage
      // A new activity starts a fresh read: the live hook keeps the first answer it got.
      key={id ?? 'none'}
      host={host}
      activityId={id}
      onOpen={(next) => {
        setStored(next)
        openActivity(host, next)
      }}
      onNavigate={(next) => openView(host, next)}
      pane={pane}
    />
  )
}

