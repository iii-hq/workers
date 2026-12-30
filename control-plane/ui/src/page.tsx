import {
  Badge,
  Button,
  EmptyState,
  type Host,
  LiveBadge,
  PageBody,
  PageHeader,
  type PageHeaderMenuItem,
  PageMain,
  type PageRenderProps,
  PageShell,
  SegmentedControl,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useDateTimeFormat, usePaneState } from '@iii-dev/console-ui/hooks'
import { Activity, MessageSquare, Pause, Plus, RefreshCw, Sparkles, Trash2 } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { fetchFederation, fetchFixes, type WorkSnapshot } from './api'
import { fetchChannels, fetchOrigin, firstInstruction, markSeen } from './api-company'
import { activityCommands, AskBar, focusAskBar, openChatOfActivity, openConversationOf, useActivityChat } from './askbar'
import type { HistoryFilters } from './board-data'
import { Briefing } from './briefing'
import { setSelection } from './chat-context'
import type { NewWorkContext } from './chat-slots'
import { cloudView } from './cloud-line'
import { HeldNote, HeldProvider, useDown } from './held'
import { CloudLinksDialog } from './cloud-links-view'
import type { CloudHandlers } from './cloud-row'
import { contextOf, isTicket } from './company'
import { DoneLine, useQuestion } from './confirm-view'
import { inProject, ScheduleDetail, SchedulesView, scheduleOf, useSchedules } from './schedules'
import { changingItems, type Fix, fixOfItem, useOnMessage, withoutDeploy } from './fix-ready'
import { ownedBy, scheduleCounts, scheduleName, splitHousekeeping } from './schedules-model'
import { ActivityDetailPage, DetailPanel } from './detail'
import { attentionLine, newBrowsers, othersChip, projectChips } from './first'
import { ProjectsStrip } from './first-view'
import { useLiveState, useMachine, useRead, useWork } from './live'
import { useBriefingScope, useMarkSeen, useSummary } from './live-company'
import { useIsPhone, useWidth } from './media'
import { type MessageHandlers, MessageRow, useMessageRows } from './messages'
import { MessageScreen } from './messagescreen'
import { heavyChip, stillHeavy } from './heavy'
import { queueEntries, spentToday, STARTING_STRIP, stripView, workViewState } from './model'
import { hasMessageBox, ownActivityId } from './model-detail'
import { channelDown, type GroupBy, isMessageItem, messageThreadOf, settleUnlinked, splitMessages, threadIdOf } from './model-messages'
import { bulkCounts, flagsOf, isScheduled } from './model-work'
import { NewWork } from './newwork'
import { openInTerminal } from './outside'
import { PreviewHost } from './preview'
import { AttentionCards, type QueueHandlers } from './queue'
import { SharingView } from './sharing'
import { pictureOf, readPicture } from './picture'
import { type HandState, useHand, useInPlace } from './still'
import { useStarted } from './started'
import { Shown, SLOW_MS, StartSteps, useKeepPicture, useLasting } from './starting'
import { dailyHref } from './rules'
import { MachineStrip } from './strip'
import type { ActivityDetail, ActivitySummary, AttentionItem, OriginLink } from './types'
import { HistoryView, PoliciesView, RecentlyResolved, ResourcesView } from './views'
import { NO_FILTERS, type Filters, type MessagePageHandlers, WorkError, WorkSkeleton, WorkView, type WorkPageHandlers } from './work'

export const PAGE_ID = 'control-plane'
export const DETAIL_PAGE_ID = 'control-plane-activity'

const NO_FIXES: Fix[] = []
const VIEWS = ['work', 'attention', 'resources', 'history', 'policies', 'sharing'] as const
export type ViewId = (typeof VIEWS)[number]

const NONE: never[] = []

function isView(value: unknown): value is ViewId {
  return typeof value === 'string' && (VIEWS as readonly string[]).includes(value)
}

/** Opens one activity as its own pane; a console without panels shows it in this one. */
export function openActivity(host: Host, activityId: string): boolean {
  if (!host.panels?.open) return false
  host.panels.open({ pageId: DETAIL_PAGE_ID, context: { activity_id: activityId } })
  return true
}

/** New work with what a finished agent was asked, already in it. */
async function askAgain(host: Host, a: Pick<ActivityDetail, 'project_id' | 'external_id'>): Promise<NewWorkContext> {
  return { mode: 'new', project_id: a.project_id, instruction: a.external_id ? await firstInstruction(host.iii, a.external_id) : '' }
}

function openView(host: Host, view: ViewId) {
  host.panels?.open({ pageId: PAGE_ID, context: { view } })
}

export function ActivityPage({ host, configurationId, ...pane }: { host: Host; configurationId: string } & PageRenderProps) {
  // Its times are written again when the person changes how the console writes them.
  useDateTimeFormat()
  const paneKey = pane.paneId || pane.tabId || 'main'
  const [view, setView] = usePaneState<ViewId>(`control-plane:view:${paneKey}`, 'work')
  // "4 new browsers" leads to the list of them, at the end of Sharing.
  const [toBrowsers, setToBrowsers] = useState(false)
  const arrived = useCallback(() => setToBrowsers(false), [])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [filters, setFilters] = useState<Filters>(NO_FILTERS)
  const [historyFilters, setHistoryFilters] = useState<HistoryFilters>({ project: 'all', kind: 'all', origin: 'any' })
  const [inline, setInline] = useState<string | null>(null)
  const [newWork, setNewWork] = useState<{ mode: 'new' | 'assign'; ticket: ActivitySummary | null; from?: Partial<NewWorkContext> } | null>(null)
  const [assigned, setAssigned] = useState<string | null>(null)
  // New work asked from the chat or from an activity's own pane: it opens once the work is here to name its ticket.
  const [asked, setAsked] = useState<NewWorkContext | null>(null)
  const [message, setMessage] = useState<{ threadId: string; draft: boolean; key: number } | null>(null)
  const [groupBy, setGroupBy] = useState<GroupBy>('person')
  const [outsideNote, setOutsideNote] = useState<{ headline: string; detail: string } | null>(null)
  const segRow = useRef<HTMLDivElement>(null)
  const { ref: widthRef, width } = useWidth()
  // The strip over the tabs has a Stop too: a hand on either keeps both still.
  const { ref: handRef, on: onPane } = useHand()
  const { ref: stripRef, on: onStrip } = useHand()
  const paneRef = useCallback(
    (el: HTMLElement | null) => {
      widthRef(el)
      handRef(el)
    },
    [widthRef, handRef],
  )
  const [round, setRound] = useState(0)
  // On a phone the tabs scroll: keep the chosen one in sight.
  useEffect(() => {
    segRow.current?.querySelector('[aria-pressed="true"], [aria-selected="true"], [aria-checked="true"]')?.scrollIntoView({ block: 'nearest', inline: 'center' })
  }, [view])
  const work = useWork(host)
  const machine = useMachine(host)
  const following = useLiveState(host, work, machine)
  const chat = useActivityChat(host)
  const [scope, setScope] = useBriefingScope()
  const summary = useSummary(host, scope)
  const schedules = useSchedules(host)
  const started = useStarted(host, selectedId)
  const federation = useRead(host, 'federation-page', useCallback(() => fetchFederation(host.iii), [host]), ['control-plane::on-federation-changed'])
  const fixes = useRead(host, 'fixes-page', useCallback(() => fetchFixes(host.iii), [host]), ['iii-cloud::on-change', 'control-plane::on-attention-required'])
  const told = useOnMessage(host, fixes.data ?? NO_FIXES, fixes.refresh)
  const channelRows = useRead(host, 'channels-page', useCallback(() => fetchChannels(host.iii), [host]), ['control-plane::on-federation-changed', 'control-plane::on-attention-required'])

  const context = pane.panelContext?.context as { view?: unknown; new_work?: NewWorkContext } | undefined
  useEffect(() => {
    if (isView(context?.view)) {
      setView(context.view)
      setInline(null)
    }
    if (context?.new_work) setAsked(context.new_work)
  }, [context, pane.panelContext?.id, setView])

  // While the machine starts, or before the first answer, the page shows the last picture it kept (contract 5.8).
  const [picture] = useState(readPicture)
  const slow = useLasting(work.data == null, SLOW_MS)
  const down = useDown(host)
  const paused = following.state === 'paused'
  const ready = work.data?.status.state === 'ready'
  const starting = !paused && !ready && (work.data != null || slow)
  const pictured = !ready && picture != null
  const raw = pictured ? picture.work : work.data
  /** When what the page shows is from, once it is not now any more. */
  const oldAt = pictured ? picture.at : paused && work.data ? following.at : null
  // Q13 (a): what no project holds stays out of every count; the Other messages fold reads `raw`.
  const snapshot = useMemo(() => {
    if (!raw) return raw
    const settled = settleUnlinked(raw)
    return { ...settled, attention: withoutDeploy(settled.attention, told) }
  }, [raw, told])
  const active = snapshot?.active ?? []
  const load = {
    loaded: snapshot != null,
    error: work.error,
    activeCount: active.length,
    completedCount: snapshot?.completed.length ?? 0,
  }
  const state = workViewState(load)
  // There is nothing to hold still until the work is here, and nothing new while the machine doesn't answer.
  const holds = (onPane || onStrip) && state === 'ready' && oldAt == null
  const hand = useMemo<HandState>(() => ({ on: holds, round, show: () => setRound((n) => n + 1) }), [holds, round])
  const phone = useIsPhone()
  const known = useMemo(() => new Map<string, ActivitySummary>(active.map((a) => [a.id, a])), [active])
  useEffect(() => {
    if (!asked || !snapshot) return
    const ticket = asked.ticket_id ? (known.get(asked.ticket_id) ?? null) : null
    setNewWork({ mode: ticket ? asked.mode : 'new', ticket, from: asked })
    setAsked(null)
  }, [asked, snapshot, known])
  // Names of what the Console already loaded, finished rows too: an origin that is a schedule shows its name.
  const nameOf = useCallback(
    (id: string) => {
      const row = known.get(id) ?? snapshot?.completed.find((a) => a.id === id)
      return row ? row.name || row.label : null
    },
    [known, snapshot],
  )
  const strip = starting ? STARTING_STRIP : stripView(machine.summary, active)
  const projects = useMemo(() => snapshot?.projects ?? [], [snapshot])
  const projectName = useCallback((id: string | null) => projects.find((p) => p.id === id)?.name ?? null, [projects])
  const spent = useMemo(() => (starting ? [] : spentToday(machine.summary, projectName)), [starting, machine.summary, projectName])

  // The detail and the preview sit beside the tree only when the pane is 1000 or wider; below that they replace it.
  const wide = width >= 1000
  const narrow = width > 0 && width < 720
  const small = narrow || phone
  const side = wide && view === 'work'
  const heavyNow = useMemo(() => (oldAt != null ? [] : stillHeavy(machine.summary?.heavy, new Set(snapshot?.completed.map((a) => a.id)))), [machine.summary, snapshot, oldAt])
  const heavy = useInPlace(
    heavyNow,
    {
      id: (h) => h.activity_id,
      // Not heavy any more, and still running: its row and its Stop stay, with what it uses now.
      left: (h) => {
        const a = known.get(h.activity_id)
        return a ? { ...h, cpu_percent: a.cpu_percent ?? 0, rss_bytes: a.rss_bytes ?? 0 } : null
      },
      asked: String(machine.summary != null),
    },
    hand,
  )
  const flags = useMemo(() => flagsOf(snapshot?.attention ?? [], known, heavy), [snapshot, known, heavy])
  const question = useQuestion({
    host,
    active,
    unused: flags.orphans,
    phone: small,
    onSettled: ({ action, target }, done) => {
      work.refresh()
      if (done && action === 'run' && target.activity_id) schedules.ran(target.activity_id)
      else schedules.refresh()
    },
    onOpenHistory: () => setView('history'),
    onOpenPolicies: () => setView('policies'),
    onOpenAttention: () => setView('attention'),
  })
  const { ask } = question
  // In a detail, only the question about what is open there.
  const lineAt = (from: 'row' | 'detail' | 'strip') => (question.request?.from === from && (from !== 'detail' || question.request.target.activity_id === selectedId) ? question.line : null)
  const sideOpen = side && (selectedId != null || question.panel)
  const drillOpen = view === 'work' && !wide && selectedId != null

  // What the chat is about follows the selection: a row, else the project filter.
  const selectedActivity = selectedId ? (known.get(selectedId) ?? null) : null
  const selectedSchedule = scheduleOf(selectedActivity, schedules.data?.rows)
  const filterProject = filters.project !== 'all' ? (projects.find((p) => p.id === filters.project) ?? null) : null
  useEffect(() => {
    setSelection(contextOf({ project: filterProject ? { id: filterProject.id, name: filterProject.name } : null, activity: selectedActivity && selectedSchedule ? { ...selectedActivity, name: scheduleName(ownedBy(selectedSchedule, selectedActivity)).name } : selectedActivity }))
  }, [filterProject, selectedActivity, selectedSchedule])

  // "Since you last looked" moves when the person leaves Activity after the briefing was visible.
  useMarkSeen(() => void markSeen(host.iii), view === 'work' && state === 'ready' && oldAt == null)

  const link = federation.data?.link
  const seen = summary.data ?? picture?.summary ?? null
  const others = othersChip(seen?.other_machines)
  const signedOut = link?.state === 'signed_out' || link?.state === 'worker_missing'
  const ranked = useMemo(() => (seen ? projectChips(seen, projects) : []), [seen, projects])
  const chips = useInPlace(ranked, { id: (c) => c.id, left: () => null, asked: String(seen != null) }, hand)
  const order = useMemo(() => chips.map((c) => c.id), [chips])
  const browsers = seen ? newBrowsers(federation.data?.chat_keys, seen.window.from) : 0

  // A message thread has no activity detail: the row, a click or Enter, opens the message screen.
  const openThread = useCallback(
    (id: string | null) => {
      const threadId = messageThreadOf(id, [...(raw?.active ?? []), ...(raw?.completed ?? [])])
      if (!threadId) return false
      ask(null)
      setSelectedId(null)
      setView('work')
      setMessage({ threadId, draft: false, key: Date.now() })
      return true
    },
    [raw, setView],
  )
  const onSelect = useCallback(
    (id: string | null) => {
      if (!openThread(id)) setSelectedId(id)
    },
    [openThread],
  )

  const onOpen = useCallback(
    (id: string) => {
      if (openThread(id)) return
      if (view !== 'work') {
        if (!openActivity(host, id)) setInline(id)
        return
      }
      ask(null)
      setSelectedId(id)
      const row = known.get(id)
      if (row && isScheduled(row)) setFilters((f) => ({ ...NO_FILTERS, show: 'schedules', scheduleSort: f.scheduleSort }))
    },
    [host, view, openThread, known, ask],
  )

  const openLink = useCallback(
    (link: NonNullable<OriginLink['link']>) => {
      const own = ownActivityId(link, PAGE_ID)
      if (link.url) window.open(link.url, '_blank', 'noopener')
      else if (own) onOpen(own)
      else if (link.page_id === 'chat' && typeof link.context?.session_id === 'string') openConversationOf(host, link.context.session_id)
      else if (link.page_id) host.panels?.openScreen?.({ screen: `ext:${link.page_id}`, relativeTo: `ext:${PAGE_ID}` }) ??
        host.panels?.open({ pageId: link.page_id, context: (link.context ?? {}) as never })
    },
    [host, onOpen],
  )

  const [linksOf, setLinksOf] = useState<string | null>(null)
  const linksProject = linksOf ? seen?.projects.find((p) => p.project_id === linksOf) : null
  const cloudHandlers = useMemo<CloudHandlers>(
    () => ({
      url: link?.url ?? null,
      onOpenPage: (context) => host.panels?.open({ pageId: 'iii-cloud', context: context as never }),
      onLinks: setLinksOf,
    }),
    [host, link?.url],
  )

  const openPane = useCallback(
    (target: { activity?: ActivitySummary | null; item?: AttentionItem }) => {
      const open = target.item?.actions.find((a) => a.open)?.open
      if (open) {
        host.panels?.open({ pageId: open.page_id, context: (open.context ?? {}) as never })
        return
      }
      const id = target.activity?.id
      if (!id) return
      void fetchOrigin(host.iii, id).then((o) => o?.link && openLink(o.link))
    },
    [host, openLink],
  )

  const openChatOf = useCallback((a: { id: string }) => void openChatOfActivity(host, a.id), [host])

  const runAgain = useCallback((a: Pick<ActivityDetail, 'project_id' | 'external_id'>) => void askAgain(host, a).then(setAsked), [host])

  const handlers: WorkPageHandlers = {
    host,
    onInspect: onOpen,
    onResources: () => setView('resources'),
    onPreview: ask,
    onChanged: work.refresh,
    channels: channelRows.data,
    onOpen,
    onNewWork: () => setNewWork({ mode: 'new', ticket: isTicket(selectedActivity?.kind ?? '') ? selectedActivity : null }),
    onAssign: (ticket) => setNewWork({ mode: 'assign', ticket }),
    onAsk: (a) => {
      setSelection(contextOf({ activity: a }))
      focusAskBar()
    },
    onMessage: (a) => {
      onSelect(a.id)
    },
    onOpenChat: openChatOf,
    onOpenTicket: (t) => openPane({ activity: t }),
    onOpenPane: openPane,
    viaCloud: () => false,
    fixOf: (item) => fixOfItem(item, told),
    changing: snapshot ? changingItems(snapshot.attention, told, [...active, ...snapshot.completed]) : [],
    machineName: federation.data?.machine_name ?? picture?.machine ?? null,
    onOpenTerminal: (a) => {
      setOutsideNote(null)
      void openInTerminal(host, a).then((r) => {
        if (r.ok) {
          // The Claude Code page takes no request to open a given session, so it opens beside this one and the person picks it there.
          host.panels?.openScreen?.({ screen: 'ext:claude-code', relativeTo: `ext:${PAGE_ID}` })
          setOutsideNote({ headline: 'Claude Code is open beside this page', detail: 'Pick this session in its list to continue it there.' })
        }
        else setOutsideNote({ headline: r.headline, detail: r.detail })
      })
    },
  }

  // Received messages: the row opens the screen; "Open in Slack" follows the thread's origin link.
  const openChannel = useCallback(
    (activityId: string | null) => {
      if (activityId) void fetchOrigin(host.iii, activityId).then((o) => o?.link?.url && window.open(o.link.url, '_blank', 'noopener'))
    },
    [host],
  )
  const messageHandlers: MessagePageHandlers = {
    onOpenMessage: (row, how) => {
      if (row.threadId) setMessage({ threadId: row.threadId, draft: how === 'draft', key: Date.now() })
    },
    onOpenChannel: (row) => openChannel(snapshot?.attention.find((i) => i.id === row.itemId)?.activity_id ?? null),
    channelDown: (channel) => channelDown(channelRows.data, channel),
  }
  const liveMessages = useMessageRows(host, (!pictured && raw?.attention) || NONE, raw?.active ?? NONE, projectName)
  const messageRows = useInPlace(pictured ? picture.messages : liveMessages, { id: (m) => m.itemId, left: (m) => m, asked: JSON.stringify([view, filters, pictured]) }, hand)
  useKeepPicture(host, PAGE_ID, ready && !work.error && work.data && summary.data ? () => pictureOf({ work: work.data as WorkSnapshot, messages: liveMessages, summary: summary.data, machine: federation.data?.machine_name ?? picture?.machine ?? null }) : null, work.at)

  // The commands of the palette.
  useEffect(() => {
    return pane.commands?.register(
      activityCommands({
        onNewWork: () => handlers.onNewWork(),
        onAssign: () => {
          const t = selectedActivity && isTicket(selectedActivity.kind) ? selectedActivity : null
          if (t) setNewWork({ mode: 'assign', ticket: t })
        },
        canAssign: () => selectedActivity != null && isTicket(selectedActivity.kind),
        onOpenChat: chat.open,
      }),
    )
    // biome-ignore lint/correctness/useExhaustiveDependencies: the handlers read the selection
  }, [pane.commands, selectedActivity, chat.open])

  // Everything in one order: what the strip talks about can be in any project, or in none.
  const showBy = (sort: 'cpu' | 'memory') => {
    setMessage(null)
    setView('work')
    setFilters({ ...NO_FILTERS, scheduleSort: filters.scheduleSort, sort })
  }

  const attentionCount = snapshot?.openAttention ?? 0
  const closeSide = () => {
    setSelectedId(null)
    ask(null)
  }

  // What touches many things at once lives in the page's menu.
  const bulk = useMemo(() => {
    return bulkCounts(active, flags, known)
  }, [flags, active, known])
  const menu: PageHeaderMenuItem[] = [
    ...(bulk.background > 0 ? [{ id: 'background', label: `Pause background work (${bulk.background})…`, icon: <Pause />, onSelect: () => handlers.onPreview({ action: 'pause', target: { selector: 'background' }, title: 'background work' }) }] : []),
    ...(bulk.unused > 0 ? [{ id: 'unused', label: `Review unused (${bulk.unused})…`, icon: <Trash2 />, onSelect: () => handlers.onPreview({ action: 'stop', target: { selector: 'unused' }, title: 'unused work' }) }] : []),
  ]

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
        cpuCount={machine.summary?.machine?.cpu_count ?? null}
        heavy={heavy.find((h) => h.activity_id === inline) ?? null}
        onOpenChat={openChatOf}
        onRunAgain={(a) => {
          setInline(null)
          runAgain(a)
        }}
        onOpenLink={openLink}
        nameOf={nameOf}
        pane={pane}
      />
    )
  }

  const previewIn = (placement: 'dialog' | 'inline') => (
    <PreviewHost
      request={question.request}
      controls={question.controls}
      found={question.found}
      known={question.known}
      projects={projects}
      placement={placement}
      onClose={() => ask(null)}
      onOpenHistory={() => setView('history')}
      onOpenPolicies={() => setView('policies')}
      onOpenAttention={() => setView('attention')}
    />
  )

  const queueHandlers: QueueHandlers = {
    host,
    onInspect: onOpen,
    onResources: () => setView('resources'),
    onPreview: ask,
    onOpenChat: openChatOf,
    onChanged: work.refresh,
    projectName,
    channels: channelRows.data,
  }

  let body: React.ReactNode
  if (view !== 'work') {
    if (view === 'attention') {
      const all = queueEntries((snapshot?.attention ?? []).filter((i) => !isMessageItem(i)), active, 500).shown
      const people = [...splitMessages(messageRows).needs, ...splitMessages(messageRows).other]
      const mh: MessageHandlers = { ...messageHandlers, host, projects, onChanged: work.refresh }
      body = (
        <div className="cp-ui-col">
          {(all.length > 0 || people.length > 0) && <span className="cp-ui-meta">{attentionLine(snapshot?.openAttention ?? 0, all)}</span>}
          {all.length === 0 && people.length === 0 ? (
            <EmptyState
              icon={Activity}
              title="Nothing needs you."
              description="Approvals, questions and failures show up here when an agent or a workflow needs a person."
              action={{ label: 'Open Work', onClick: () => setView('work') }}
              compact
            />
          ) : (
            <AttentionCards entries={all} handlers={queueHandlers}>
              {people.length > 0 && (
                <div className="cp-ms-attn" role="list" aria-label="Messages">
                  {people.map((r) => (
                    <MessageRow key={r.itemId} row={r} handlers={mh} narrow={small} now={snapshot?.at ?? Date.now()} />
                  ))}
                </div>
              )}
            </AttentionCards>
          )}
          <RecentlyResolved host={host} activities={[...(raw?.active ?? []), ...(raw?.completed ?? [])]} />
        </div>
      )
    } else if (view === 'resources') {
      body = (
        <ResourcesView
          host={host}
          configurationId={configurationId}
          active={active}
          projects={projects}
          onOpen={onOpen}
          onStop={(a) => ask({ action: 'stop', target: { activity_id: a.id }, title: a.name })}
        />
      )
    } else if (view === 'history') {
      body = <HistoryView host={host} projects={projects} onOpen={onOpen} filters={historyFilters} onFilters={setHistoryFilters} />
    } else if (view === 'policies') {
      body = <PoliciesView host={host} configurationId={configurationId} projects={projects} />
    } else {
      body = <SharingView host={host} active={active} toBrowsers={toBrowsers} onBrowsers={arrived} onChannels={channelRows.refresh} />
    }
  } else if (state === 'loading' && !starting) body = <WorkSkeleton phone={small} />
  else if (starting && !pictured) body = null
  else if (state === 'error') body = <WorkError message={work.error ?? ''} onRetry={work.refresh} />
  else if (snapshot) {
    const rowLine = lineAt('row') && question.request?.target.activity_id ? { id: question.request.target.activity_id, node: lineAt('row') } : null
    const detail = selectedSchedule && selectedActivity && schedules.data ? (
      <ScheduleDetail
        host={host}
        key={selectedSchedule.id}
        row={selectedSchedule}
        all={schedules.data}
        activity={selectedActivity}
        layout={wide ? 'side' : 'drill'}
        projectName={projectName}
        line={lineAt('detail')}
        onClose={closeSide}
        onAsk={ask}
        onOpen={onOpen}
        onOpenConversation={(id) => openConversationOf(host, id)}
        onChanged={schedules.refresh}
      />
    ) : selectedId ? (
      <DetailPanel
        host={host}
        key={selectedId}
        activityId={selectedId}
        layout={wide ? 'side' : 'drill'}
        onClose={closeSide}
        onOpen={onOpen}
        onNavigate={setView}
        onPreview={ask}
        line={lineAt('detail')}
        onMaximize={() => openActivity(host, selectedId)}
        cpuCount={machine.summary?.machine?.cpu_count ?? null}
        heavy={heavy.find((h) => h.activity_id === selectedId) ?? null}
        onOpenChat={openChatOf}
        onRunAgain={runAgain}
        onOpenLink={openLink}
        nameOf={nameOf}
        onOpenTerminal={handlers.onOpenTerminal}
      />
    ) : null
    const panel = question.panel ? previewIn('inline') : detail
    if (message) {
      const open = (raw ?? snapshot).attention.find((i) => isMessageItem(i) && threadIdOf(i) === message.threadId)
      body = (
        <MessageScreen
          host={host}
          key={message.key}
          threadId={message.threadId}
          startDraft={message.draft}
          projects={projects}
          chips={chips}
          activities={snapshot.active}
          cloudOf={(id) => cloudView(seen?.projects.find((p) => p.project_id === id), false)}
          now={snapshot.at}
          onBack={() => setMessage(null)}
          onChanged={work.refresh}
          onOpenChannel={() => openChannel(open?.activity_id ?? message.threadId)}
          onShowInWork={(id) => {
            setMessage(null)
            setFilters({ ...filters, show: 'all', project: id })
          }}
          onOpenChannels={() => {
            setMessage(null)
            setView('sharing')
          }}
        />
      )
    } else if (drillOpen) body = panel
    else {
      const list = (
        <WorkView
          snapshot={snapshot}
          machine={machine.summary}
          heavy={heavy}
          perCore={machine.perCore}
          handlers={handlers}
          filters={filters}
          onFilters={setFilters}
          selectedId={selectedId}
          onSelect={onSelect}
          onOpenAttention={() => setView('attention')}
          summary={seen}
          order={order}
          beside={sideOpen ? (question.panel ? 'preview' : 'detail') : null}
          marks={question.marks}
          line={rowLine}
          cloudHandlers={cloudHandlers}
          phone={small}
          result={
            question.done ?? (outsideNote ? (
              <StatusPanel
                variant="info"
                headline={outsideNote.headline}
                detail={outsideNote.detail}
                action={
                  <Button size="sm" variant="ghost" onClick={() => setOutsideNote(null)}>
                    Close
                  </Button>
                }
              />
            ) : assigned ? (
              <DoneLine headline={`Assigned ${assigned} to an agent`} detail="It is under the ticket, which is in progress" onClose={() => setAssigned(null)} />
            ) : undefined)
          }
          started={started}
          onOpenConversation={(id) => openConversationOf(host, id)}
          briefing={
            <Briefing
              summary={{ ...summary, data: seen }}
              scope={scope}
              onScope={setScope}
              projects={projects}
              selectedProjectId={filters.project !== 'all' ? filters.project : null}
              onSelectProject={(id) => setFilters({ ...filters, project: id ?? 'all' })}
              newBrowsers={browsers}
              onOpenBrowsers={() => {
                setToBrowsers(true)
                setView('sharing')
              }}
              asOf={following.state === 'reconnecting' && !pictured ? following.at : null}
              phone={small}
            />
          }
          messageHandlers={messageHandlers}
          messageRows={messageRows}
          scheduleCounts={schedules.data && scheduleCounts(splitHousekeeping(schedules.data.rows.filter((r) => inProject(r, active, filters.project !== 'all' ? filters.project : null))).rows, schedules.data, Date.now())}
          schedules={
            <SchedulesView
              data={schedules}
              activities={active}
              projectName={projectName}
              project={filters.project !== 'all' ? filters.project : null}
              search={filters.search}
              sort={filters.scheduleSort}
              selectedId={selectedId}
              onSelect={onSelect}
              onAsk={ask}
              onOpenConversation={(id) => openConversationOf(host, id)}
              onNewWork={handlers.onNewWork}
              onClear={() => setFilters({ ...filters, search: '', project: 'all' })}
              line={rowLine}
              narrow={small}
              tight={sideOpen}
            />
          }
          groupBy={groupBy}
          onGroupBy={setGroupBy}
        />
      )
      body = (
        <>
          <ProjectsStrip
            chips={chips}
            selectedId={filters.project !== 'all' ? filters.project : null}
            onSelect={(id) => setFilters({ ...filters, project: id ?? 'all' })}
            others={others && { chip: others, href: link?.url ? `${link.url}/account/machines` : null }}
            onSignIn={signedOut ? () => setView('sharing') : undefined}
            phone={small}
          />
          {sideOpen ? (
            <div className="cp-ui-split">
              {list}
              {panel}
            </div>
          ) : (
            list
          )}
        </>
      )
    }
  }

  const newWorkView = newWork && (
    <NewWork
      host={host}
      mode={newWork.mode}
      onClose={() => setNewWork(null)}
      projects={projects}
      active={active}
      projectInView={filters.project !== 'all' ? filters.project : (selectedActivity?.project_id ?? null)}
      ticket={newWork.ticket}
      from={newWork.from}
      phone={small}
      offline={paused || down}
      onMade={({ activityId, scheduled, ticket }) => {
        setNewWork(null)
        setView('work')
        setAssigned(ticket)
        if (scheduled) {
          // The new schedule, open in its list.
          setMessage(null)
          setFilters({ ...NO_FILTERS, show: 'schedules', scheduleSort: filters.scheduleSort })
          setSelectedId(activityId)
          schedules.refresh()
        } else started.refresh()
        work.refresh()
      }}
      onShowTicket={(id) => {
        setNewWork(null)
        setSelectedId(id)
      }}
      onOpenModels={() => host.panels?.openScreen?.({ screen: 'workers' })}
    />
  )
  // Everything again; a client that gave up only comes back with the page.
  const reload = () => {
    if (following.gaveUp) window.location.reload()
    else for (const read of [work, machine, summary, schedules, federation, channelRows]) read.refresh()
  }
  // One text box per screen: where another one is open, the ask bar leaves and the header asks instead.
  const writing = Boolean((small && drillOpen && selectedSchedule) || (view === 'work' && (message != null || (!question.panel && selectedActivity != null && hasMessageBox(selectedActivity)))))
  const startWork = (
    <Button size="sm" variant="primary" onClick={handlers.onNewWork}>
      <Plus size={16} />
      New work
    </Button>
  )

  return (
    <HeldProvider held={down} hand={hand}>
      <PageShell>
        <PageHeader
          icon={<Activity />}
          title="Activity"
          onClose={pane.onRequestClose}
          menu={menu.length > 0 ? menu : undefined}
          actions={
            <>
              {writing && (
                <Button size="sm" variant="ghost" onClick={chat.open} disabled={!chat.available}>
                  <Sparkles size={16} />
                  Ask
                </Button>
              )}
              <Button size="sm" variant="ghost" aria-pressed={chat.isOpen} aria-label="Chat" onClick={chat.isOpen ? chat.close : chat.open} disabled={!chat.available}>
                <MessageSquare size={16} />
                {!(small && paused) && 'Chat'}
              </Button>
              <LiveBadge
                live={!starting && following.state === 'live'}
                busy={!starting && following.state === 'reconnecting'}
                label={starting ? 'Starting' : paused ? 'Paused' : following.state === 'live' ? undefined : following.at == null ? 'Connecting…' : 'Reconnecting…'}
                title={paused ? "The control plane isn't answering. Your work keeps running." : undefined}
              />
              {paused && (
                <Button size="sm" variant="secondary" onClick={reload}>
                  <RefreshCw size={16} />
                  Reload
                </Button>
              )}
            </>
          }
        />
        <div ref={stripRef} className="cp-ui-through">
          <MachineStrip
            view={strip}
            perCore={starting ? null : machine.perCore}
            heavy={heavyChip(heavy)}
            line={question.stopping ? null : lineAt('strip')}
            stopping={question.stopping}
            stopped={question.stopped}
            sorted={view === 'work' && filters.show === 'all' && filters.sort === 'cpu'}
            loading={machine.summary == null && !starting && !paused && work.loading}
            phone={small}
            old={paused || down}
            onSort={() => (view === 'work' && filters.show === 'all' && filters.sort === 'cpu' ? setFilters({ ...filters, sort: 'tree' }) : showBy('cpu'))}
            onShow={showBy}
            onStop={(h) => ask({ action: 'stop', target: { activity_id: h.activity_id }, title: h.name, from: 'strip' })}
            onOpenHistory={() => setView('history')}
            spent={spent}
            limit={{ usd: machine.summary?.cost_today?.limit_usd ?? null, href: dailyHref(configurationId) }}
            onOpen={onOpen}
          />
        </div>
        <PageBody side={pane.panelSide}>
          <PageMain>
            <div className={`nui-root cp-ui-pane ${small ? 'is-narrow' : ''} ${down ? 'is-held' : ''}`} ref={paneRef}>
              <div className="cp-fs-col">
                {!message && (
                  <div className="cp-fs-tabs">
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
                    {!small && !starting && startWork}
                  </div>
                )}
                {starting && <StartSteps machine={federation.data?.machine_name ?? picture?.machine ?? null} />}
                <Shown at={oldAt} note={down && <HeldNote />}>
                  {body}
                </Shown>
              </div>
            </div>
            {!writing && (
              <div className={`cp-fs-dock ${small ? 'is-narrow' : ''}`}>
                <div className="cp-fs-dock-in">
                  {small && !starting && (
                    <Button className="cp-fs-new" size="lg" variant="primary" aria-label="New work" onClick={handlers.onNewWork}>
                      <Plus size={18} />
                    </Button>
                  )}
                  <AskBar host={host} projects={projects} narrow={small} offline={paused || down} starting={starting} />
                </div>
              </div>
            )}
          </PageMain>
        </PageBody>
        {!(view === 'work' && wide) && question.panel && previewIn('dialog')}
        {newWorkView}
        {linksProject && <CloudLinksDialog host={host} project={linksProject} onChanged={summary.refresh} onClose={() => setLinksOf(null)} />}
      </PageShell>
    </HeldProvider>
  )
}

/** The activity pane: one activity, opened from the page or from a node. */
export function ActivityPane({ host, ...pane }: { host: Host } & PageRenderProps) {
  useDateTimeFormat()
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
      onOpenChat={(a) => a.external_id && openConversationOf(host, a.external_id)}
      onRunAgain={(a) => void askAgain(host, a).then((new_work) => host.panels?.open({ pageId: PAGE_ID, context: { new_work: { ...new_work } } }))}
      pane={pane}
    />
  )
}

