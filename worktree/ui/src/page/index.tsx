/**
 * The worktrees page (page `worktree`): the standard page chrome
 * (PageShell/PageHeader from @iii-dev/console-ui) over a live repo →
 * worktree → session topology graph (./WorktreeGraph) and a per-worktree
 * detail column (./WorktreeDetailPanel). Data is `worktree::list
 * {include_status:true}`, refreshed on every call of the six
 * `worktree::on-*` lifecycle functions it observes, and on tab focus while
 * the observers are unavailable (`useWorkerLive`). Read-only on purpose:
 * create / claim / land stay in agent + CLI flows.
 *
 * Layout adapts to the width the page HAS (`useContainerNarrow` on its own
 * body, not a viewport media query — the console can host it in panes of
 * any size). Wide: the graph is the workspace hero with the detail as a
 * fixed-width sidebar column beside it. Under NARROW_BELOW px it becomes
 * a drill-in flow: the graph fills the pane and selecting a worktree
 * swaps it for the detail panel with a ← back button.
 *
 * The host only mounts this page when the worktree worker is connected, so
 * there is no presence gate here; a failed `worktree::list` surfaces as the
 * "failed to load worktrees" alert, or above the last list where there is one.
 */

import {
  Button,
  EmptyState,
  type Host,
  PageHeader,
  type PageRenderProps,
  PageShell,
  Skeleton,
  LiveBadge,
  StatusPanel,
  uiClasses,
} from '@iii-dev/console-ui'
import { formatDateTime } from '@iii-dev/console-ui/format'
import {
  useContainerNarrow,
  useDateTimeFormat,
  useWorkerLive,
} from '@iii-dev/console-ui/hooks'
import { CircleAlert, GitBranch, RefreshCw } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { WorktreeDetailPanel } from './WorktreeDetailPanel'
import { WorktreeGraph } from './WorktreeGraph'
import {
  cn,
  listWorktrees,
  WORKTREE_LIST_FUNCTION_ID,
  WORKTREE_LIFECYCLE_FUNCTIONS,
  type WorktreeInfo,
} from './worktree-data'

/** Container width (px) below which the page collapses to the drill-in
 * graph ⇄ detail flow: the detail column (300) plus a usable slice of the
 * graph's repo + worktree columns. */
const NARROW_BELOW = 860

const NO_WORKTREES: WorktreeInfo[] = []

export function WorktreesPage({
  host,
  panelSide = 'left',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  // Per-tab handler id (host.iii namespaces it `::<browserId>`); the `iii::`
  // prefix keeps the per-event invocations out of the trace feed.
  const { data, loading, error, live, refresh, fresh, readAt } = useWorkerLive({
    iii: host.iii,
    sources: WORKTREE_LIFECYCLE_FUNCTIONS,
    fetch: () => listWorktrees(host),
    handlerId: 'iii::worktree-ui::events',
    remember: [WORKTREE_LIST_FUNCTION_ID],
  })
  const worktrees = data ?? NO_WORKTREES

  const [selectedId, setSelectedId] = useState<string | null>(null)
  const selected = useMemo(
    () => worktrees.find((w) => w.worktree_id === selectedId) ?? null,
    [worktrees, selectedId],
  )

  // A palette "worktrees" row (or any other host.panels.open caller) selects
  // a worktree by id through the standard panelContext channel.
  const appliedContextRef = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    appliedContextRef.current = panelContext.id
    const context = panelContext.context
    const worktreeId =
      context && typeof context === 'object' && !Array.isArray(context)
        ? (context as Record<string, unknown>).worktreeId
        : null
    if (typeof worktreeId === 'string' && worktreeId) setSelectedId(worktreeId)
  }, [panelContext])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'refresh',
          title: 'Refresh worktrees',
          detail: 'Re-read the worktree registry',
          keywords: ['reload'],
          run: refresh,
        },
        {
          id: 'close-detail',
          title: 'Close worktree details',
          detail: 'Back to the topology graph',
          keywords: ['back', 'deselect'],
          shortcut: 'Escape',
          enabled: () => selected !== null,
          run: () => setSelectedId(null),
        },
      ]),
    [commands, refresh, selected],
  )

  const { ref: bodyRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })

  const countLabel = loading && !data ? '...' : String(worktrees.length)
  // From the tab's memory, until this page has read the list itself.
  const old = data !== null && !fresh
  const dateTimeFormat = useDateTimeFormat()
  const asOf = readAt
    ? `as of ${formatDateTime(
        readAt,
        { date: { dateStyle: 'medium' }, time: { timeStyle: 'short' } },
        dateTimeFormat,
      )}`
    : ''

  // Narrow: one pane at a time — selecting a worktree drills into its
  // detail, back deselects. A worktree removed out from under the
  // selection (landed / removed event) drops `selected` and falls back
  // to the graph on its own.
  const showCanvas = !narrow || selected === null

  return (
    <PageShell className="wt-ui-shell">
      <PageHeader
        icon={<GitBranch />}
        title="Worktrees"
        description={`${countLabel} managed`}
        actions={
          <>
            <LiveBadge
              live={live && !old}
              label={
                old ? (loading ? 'Updating' : 'Not updated') : undefined
              }
              title={
                old
                  ? `from an earlier read, ${asOf}`
                  : live
                    ? 'updates arrive through the worktree lifecycle observers'
                    : 'observers unavailable; refreshing when the tab regains focus'
              }
            />
            <Button
              variant="ghost"
              size="sm"
              onClick={refresh}
              disabled={loading}
            >
              <RefreshCw
                size={16}
                className={cn('wt-ui-refresh-icon', loading && uiClasses.spin)}
                aria-hidden
              />
              refresh
            </Button>
          </>
        }
        onClose={onRequestClose}
      />

      <div
        className={cn(
          'wt-ui-body',
          narrow && 'narrow',
          panelSide === 'right' && 'right',
        )}
        ref={bodyRef}
      >
        {showCanvas ? (
          <div className="wt-ui-canvas" tabIndex={-1} data-autofocus="">
            {error ? (
              <StatusPanel
                variant={data ? 'warn' : 'alert'}
                icon={<CircleAlert size={18} aria-hidden />}
                headline={
                  data
                    ? `could not update; shown ${asOf}`
                    : 'failed to load worktrees'
                }
                detail={error}
              />
            ) : null}
            {error && !data ? null : loading && worktrees.length === 0 ? (
              <div className="wt-ui-skel" aria-hidden>
                <Skeleton className="bar w40" />
                <Skeleton className="bar w75" />
                <Skeleton className="bar w60" />
              </div>
            ) : worktrees.length === 0 ? (
              <EmptyState
                icon={GitBranch}
                title="no worktrees yet"
                description="worktrees are isolated checkouts for parallel agent work: each agent gets its own branch and directory, then lands finished work back with worktree::land. create one from a chat's directory picker, ask an agent to call worktree::create, or run it from the CLI: iii call worktree::create"
              />
            ) : (
              <WorktreeGraph
                worktrees={worktrees}
                selectedId={selectedId}
                onSelect={(id) =>
                  setSelectedId((cur) => (cur === id ? null : id))
                }
              />
            )}
          </div>
        ) : null}
        {selected ? (
          <WorktreeDetailPanel
            worktree={selected}
            narrow={narrow}
            onClose={() => setSelectedId(null)}
          />
        ) : null}
      </div>
    </PageShell>
  )
}
