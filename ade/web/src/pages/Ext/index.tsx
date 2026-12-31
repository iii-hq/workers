/**
 * A worker-injected page from the pages slot registry — a workspace-tab
 * column (`ext:<page-id>` screens) or the whole isolated `#/worker/…`
 * shell. The page body arrives pre-wrapped in its `data-iii-ui` scope
 * element + ErrorBoundary (lib/ui-loader.tsx).
 *
 * If the page a user is looking at disappears during a worker reload or
 * disconnect, its pane stays put and renders a lightweight waiting notice.
 * Assets typically return within a second of the tab's
 * `ade::ui::on-assets-changed` sync;
 * keeping the route stable prevents that transient gap from opening Traces.
 * On an engine the person has not marked as trusted no such page comes: the
 * notice says so and opens Engines.
 */

import { useLayoutEffect, useMemo, useRef } from 'react'
import { engineUi } from '@/components/engine/engine-ui'
import { EmptyState } from '@/components/ui/EmptyState'
import { PageHeader, PageShell } from '@/components/ui/PageChrome'
import { useFreshContext, usePanelContext } from '@/lib/panel-context'
import {
  useExtPages,
  useWorkerPagesOff,
  WORKER_PAGES_OFF,
} from '@/lib/ui-slots'
import type {
  LentTabs,
  PageCommandsApi,
  PanelSide,
} from '@/types/injectable-ui'

interface ExtPageProps {
  /** The registered page to render. */
  pageId: string
  /** The standalone shell always shows its page. */
  visible?: boolean
  /**
   * Which side of the workspace tab this pane occupies — forwarded to the
   * page render so extensions can mirror their layout (e.g. put a sidebar
   * against the outer edge). Defaults to `'left'`, the single-column case.
   */
  panelSide?: PanelSide
  /**
   * Stable id of the hosting workspace tab — forwarded so extensions can
   * key per-tab UI state. Empty when rendered outside a workspace tab.
   */
  tabId?: string
  /**
   * Stable id of the hosting pane inside that tab — forwarded so a page
   * opened twice in one tab keys per-instance state. Empty outside a tab.
   */
  paneId?: string
  /**
   * Close the hosting pane — forwarded so the page's `PageHeader` ✕ works.
   * Absent when rendered outside a closable pane.
   */
  onRequestClose?: () => void
  /**
   * The active chat conversation's working directory — forwarded live so
   * filesystem-shaped pages can follow the chat's folder.
   */
  workingDir?: string | null
  /** The chat the page belongs to, else the one used last. */
  conversationId?: string | null
  /** The page is this chat's own: only what that chat sends reaches it. */
  ownedByChat?: boolean
  /** Report unsaved work so closing the pane or workspace asks first. */
  setDirty?: (dirty: boolean | string) => void
  commands?: PageCommandsApi
  /** Where a panel's row can show the page's own tabs. */
  onLendTabs?: (pageTabId: string, tabs: LentTabs | null) => void
  onBringToFront?: () => void
}

export function ExtPage({
  pageId,
  visible = true,
  panelSide = 'left',
  tabId = '',
  paneId = '',
  onRequestClose,
  workingDir,
  conversationId,
  ownedByChat = false,
  setDirty,
  commands,
  onLendTabs,
  onBringToFront,
}: ExtPageProps) {
  const pages = useExtPages()
  const pagesOff = useWorkerPagesOff()
  const page = [...pages].reverse().find((p) => p.id === pageId)
  const owner = ownedByChat ? (conversationId ?? null) : null
  const panelContext = useFreshContext(
    paneId,
    usePanelContext(pageId, owner ?? undefined),
    owner,
    page !== undefined,
  )
  const lendTabs = useMemo(
    () =>
      onLendTabs && ((tabs: LentTabs | null) => onLendTabs(paneId, tabs)),
    [onLendTabs, paneId],
  )
  // The same function at every draw, for a page that names it in an effect.
  const bringRef = useRef(onBringToFront)
  bringRef.current = onBringToFront
  const canBring = onBringToFront !== undefined
  const bringToFront = useMemo(
    () => (canBring ? () => bringRef.current?.() : undefined),
    [canBring],
  )
  // What a page lends goes with it, also when its worker brings a new one. In
  // the layout phase: the new one may lend its own in the same commit.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is the trigger.
  useLayoutEffect(() => () => lendTabs?.(null), [lendTabs, page])

  if (!page) {
    return (
      <PageShell aria-label={pageId}>
        <PageHeader
          title={pageId}
          description={pagesOff ? undefined : 'Waiting for worker'}
          onClose={onRequestClose}
        />
        <div className="flex flex-1 items-center justify-center">
          {pagesOff ? (
            <EmptyState
              {...WORKER_PAGES_OFF}
              action={{ label: 'Open Engines', onClick: engineUi.openList }}
            />
          ) : (
            <EmptyState
              title="Waiting for worker page"
              description={`This page will open when the worker registers '${pageId}'.`}
            />
          )}
        </div>
      </PageShell>
    )
  }

  const Body = page.render
  return (
    <div className="flex-1 min-h-0 overflow-y-auto">
      <Body
        visible={visible}
        panelSide={panelSide}
        tabId={tabId}
        paneId={paneId}
        onRequestClose={onRequestClose}
        workingDir={workingDir}
        panelContext={panelContext}
        conversationId={conversationId}
        setDirty={setDirty}
        commands={commands}
        lendTabs={lendTabs}
        bringToFront={bringToFront}
      />
    </div>
  )
}
