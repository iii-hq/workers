/**
 * The memory page (page `memory`): the standard page chrome (PageShell/
 * PageHeader from @iii-dev/console-ui) over the bank rail (navigation
 * column) and the selected bank's workspace — rules, memories, graph, and
 * turn preview behind one segmented control in the workspace header.
 * Everything re-reads live off `memory::on-item-changed` /
 * `memory::on-bank-changed` (re-read on tab focus while the observers are
 * unavailable, see useMemoryLive). Memory that acts visibly, not
 * magically — watch a memory appear the moment it's learned.
 *
 * Layout adapts to the width the page HAS (`useContainerNarrow` on its own
 * body, not a viewport media query — the console can host it in panes of
 * any size). Under NARROW_BELOW px it becomes a drill-in flow: the bank
 * list fills the width, opening a bank swaps in its workspace with a ←
 * back button.
 *
 * Unsaved edits anywhere (rule editors, in-place memory edits, the
 * new-memory draft) count into one page-level guard; bank/panel/back
 * navigation asks before discarding them.
 *
 * No presence gate: the host only mounts this page while the memory worker's
 * script is loaded, which already tracks worker connectedness through its
 * asset observers.
 */

import {
  Button,
  EmptyState,
  type Host,
  IconButton,
  PageHeader,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  SegmentedControl,
  LiveBadge,
  StatusPanel,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { ArrowLeft, Brain, RefreshCw } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { BankRail } from './BankRail'
import { parseView } from './kept-view'
import { MemoriesPanel } from './MemoriesPanel'
import { MemoryGraph } from './MemoryGraph'
import {
  createBank,
  deleteMemory,
  type MemoryItem,
  openConversation,
  pinMemory,
  reloadStore,
  saveMemory,
  saveRule,
  updateMemory,
} from './memory-data'
import { ProviderNotice } from './ProviderNotice'
import { RecallPanel } from './RecallPanel'
import { RulesPanel } from './RulesPanel'
import { useMemoryLive } from './useMemoryLive'

/** Container width (px) below which the page collapses to the drill-in
 * banks ⇄ workspace flow. */
const NARROW_BELOW = 800

type Panel = 'memories' | 'graph' | 'rules' | 'recall'

// Team review decision: rules are the most important surface — what goes
// in the system prompt — so they lead the tab order.
const PANEL_OPTIONS: { value: Panel; label: string }[] = [
  { value: 'rules', label: 'Rules' },
  { value: 'memories', label: 'Memories' },
  { value: 'graph', label: 'Graph' },
  { value: 'recall', label: 'Preview' },
]

const isPanel = (v: string | null): v is Panel =>
  v === 'rules' || v === 'memories' || v === 'graph' || v === 'recall'

/** The newest open request each pane has answered. The console hands it in
 * again when the page comes back, and it must not win twice. */
const answered = new Map<string, number>()
/** The newest any pane has. One that comes back to its own place later, in
 * another workspace tab, is not who it was meant for. */
let newestAnswered = 0

export function MemoryPage({
  host,
  panelSide = 'left',
  tabId = '',
  paneId = '',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const paneKey = paneId || tabId || 'page'
  const storageKey = `memory-ui:${paneKey}`
  const [kept, keep] = usePaneState<unknown>(`${storageKey}:view`, null)
  const [left] = useState(() => parseView(kept))
  const [meantForOthers] = useState(left.bank === null ? 0 : newestAnswered)
  // Narrow drill-in position: the bank list until the user opens one.
  const [drilled, setDrilled] = useState(left.drilled)
  const {
    banks,
    selected,
    setSelected,
    memories,
    total,
    offset,
    setOffset,
    pageSize,
    rules,
    includeSuperseded,
    setIncludeSuperseded,
    tag,
    setTag,
    tags,
    loading,
    error,
    live,
    refresh,
  } = useMemoryLive(host, left, () => setDrilled(false))
  useEffect(
    () => keep({ bank: selected, tag, includeSuperseded, drilled }),
    [keep, selected, tag, includeSuperseded, drilled],
  )

  const [storedPanel, setPanelState] = usePaneState<string>(
    `${storageKey}:panel`,
    'rules',
  )
  const panel: Panel = isPanel(storedPanel) ? storedPanel : 'rules'
  const [busy, setBusy] = useState(false)
  const [actionError, setActionError] = useState<string | null>(null)

  const { ref: rootRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })

  // Open editors report unsaved edits up as +1/−1 deltas (several can be
  // dirty at once); navigating away asks before discarding them.
  const dirtyCount = useRef(0)
  const reportDirty = useCallback((delta: number) => {
    dirtyCount.current += delta
  }, [])
  const { confirm, dialog } = useConfirm()
  const confirmDiscard = async () =>
    dirtyCount.current <= 0 || confirm({ title: 'Discard unsaved changes?', confirmLabel: 'Discard', tone: 'danger' })

  // Resolves to whether the mutation landed, so children keep their
  // drafts when it did not (a failed save must not eat the input).
  const act = useCallback(
    async (action: () => Promise<void>): Promise<boolean> => {
      setBusy(true)
      setActionError(null)
      try {
        await action()
        refresh()
        return true
      } catch (err) {
        setActionError(errorMessage(err))
        return false
      } finally {
        setBusy(false)
      }
    },
    [refresh],
  )

  const setPanel = async (next: Panel) => {
    if (next === panel) return
    if (!(await confirmDiscard())) return
    setPanelState(next)
  }

  const openBank = async (bank: string) => {
    if (bank !== selected) {
      if (!(await confirmDiscard())) return
      setSelected(bank)
    }
    setDrilled(true)
  }
  const backToBanks = async () => {
    if (!(await confirmDiscard())) return
    setDrilled(false)
  }

  // Palette rows for a bank/memory (see palette.ts) select it here once the
  // page is open. `panelContext.id` is monotonic, so a repeated identical
  // click still re-applies.
  const shellRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (
      !panelContext ||
      panelContext.id === answered.get(paneKey) ||
      panelContext.id <= meantForOthers
    )
      return
    answered.set(paneKey, panelContext.id)
    newestAnswered = Math.max(newestAnswered, panelContext.id)
    const context = panelContext.context as {
      type?: string
      bank?: string
    } | null
    if (!context || typeof context.bank !== 'string') return
    openBank(context.bank)
    if (context.type === 'memory') {
      // The tag it was filtered by may not be that memory's.
      setTag(null)
      setPanel('memories')
    }
  }, [panelContext, paneKey, meantForOthers, openBank, setPanel, setTag])

  // The page's primary verbs, for the palette and for the keyboard while
  // this pane has the focus.
  useEffect(
    () =>
      commands?.register([
        {
          id: 'reload',
          title: 'Reload from disk',
          detail: 'Re-read every bank — picks up hand-edited files',
          enabled: () => !loading && !busy,
          run: () => void act(() => reloadStore(host)),
        },
        {
          id: 'new-bank',
          title: 'New bank',
          detail: 'Create a named memory scope',
          run: () => {
            if (narrow && drilled) backToBanks()
            window.requestAnimationFrame(() => {
              shellRef.current
                ?.querySelector<HTMLElement>('[data-mem-new-bank-input]')
                ?.focus()
            })
          },
        },
      ]),
    [commands, host, act, loading, busy, narrow, drilled, backToBanks],
  )

  const bankInfo = selected
    ? (banks.find((b) => b.name === selected) ?? null)
    : null

  // Narrow: one pane at a time — the bank list, or the opened workspace.
  const showRail = !narrow || !drilled || selected === null
  const showDoc = !narrow || (drilled && selected !== null)

  return (
    <PageShell ref={shellRef} className="mem-ui-shell">
      {dialog}
      <PageHeader
        icon={<Brain size={16} />}
        title="Memory"
        description="Banks of rules and memories, injected per turn"
        actions={
          <>
            <LiveBadge
              live={live}
              title={
                live
                  ? 'updates arrive through observers of the memory change functions'
                  : 'live observers unavailable; refreshing on tab focus'
              }
            />
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void act(() => reloadStore(host))}
              disabled={loading || busy}
              title="re-read every bank from disk — picks up hand-edited rules/memories files (live events already keep this page current otherwise)"
            >
              <RefreshCw
                size={16}
                className={loading || busy ? uiClasses.spin : undefined}
                aria-hidden
              />
              reload from disk
            </Button>
          </>
        }
        onClose={onRequestClose}
      />
      <ProviderNotice host={host} />

      <div
        className={`mem-ui-body${narrow ? ' narrow' : ''}${panelSide === 'right' ? ' right' : ''}`}
        ref={rootRef}
      >
        {showRail ? (
          <PageSidebar
            label="bank list"
            side={panelSide}
            collapsible
            storageKey="memory:banks"
            defaultWidth={232}
            narrow={narrow}
            className="mem-ui-rail"
            header={
              <div className="mem-ui-col-head">
                <span className={uiClasses.eyebrow}>Banks</span>
                <span className="spacer" />
                {loading && banks.length === 0 ? null : (
                  <span className="count">{banks.length}</span>
                )}
              </div>
            }
          >
            <BankRail
              banks={banks}
              selected={selected}
              loading={loading}
              onSelect={openBank}
              onCreate={(name) => act(() => createBank(host, name))}
              creating={busy}
              autofocusFirst={selected === null}
            />
          </PageSidebar>
        ) : null}

        {showDoc ? (
          <section className="mem-ui-doc" aria-label="bank workspace">
            {error ? (
              <StatusPanel
                variant="alert"
                className="mem-ui-error-panel"
                headline="memory could not be loaded."
                detail={error}
                action={
                  <Button variant="ghost" size="sm" onClick={refresh}>
                    retry
                  </Button>
                }
              />
            ) : selected === null ? (
              <EmptyState
                icon={Brain}
                title="No banks yet"
                description="create one on the left, or just chat: the default bank materializes when the first memory is saved."
              />
            ) : (
              <>
                <header className="mem-ui-doc-head">
                  {narrow ? (
                    <IconButton label="back to banks" onClick={backToBanks}>
                      <ArrowLeft size={16} aria-hidden />
                    </IconButton>
                  ) : null}
                  <div className="mem-ui-doc-identity">
                    <span className="mem-ui-doc-name" title={selected}>
                      <span className="txt">{selected}</span>
                    </span>
                    {bankInfo ? (
                      <span className="mem-ui-doc-crumb">
                        {bankInfo.memories} memories · {bankInfo.pinned} pinned
                        · {bankInfo.rules} rules
                      </span>
                    ) : null}
                  </div>
                  <SegmentedControl<Panel>
                    value={panel}
                    onChange={setPanel}
                    options={PANEL_OPTIONS}
                    aria-label="memory panel"
                  />
                </header>

                {actionError ? (
                  <StatusPanel
                    variant="alert"
                    role="alert"
                    className="mem-ui-banner"
                    headline="the last action failed."
                    detail={actionError}
                    action={
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => setActionError(null)}
                      >
                        dismiss
                      </Button>
                    }
                  />
                ) : null}

                <div className="mem-ui-doc-scroll">
                  {panel === 'memories' ? (
                    <MemoriesPanel
                      key={selected}
                      host={host}
                      bank={selected}
                      memories={memories}
                      total={total}
                      offset={offset}
                      pageSize={pageSize}
                      onOffsetChange={setOffset}
                      includeSuperseded={includeSuperseded}
                      onToggleSuperseded={setIncludeSuperseded}
                      tag={tag}
                      onTagChange={setTag}
                      tags={tags}
                      onOpenChat={openConversation}
                      onSave={(text) =>
                        act(() => saveMemory(host, selected, text, false))
                      }
                      onPin={(memory: MemoryItem) =>
                        void act(() =>
                          pinMemory(host, selected, memory.id, !memory.pinned),
                        )
                      }
                      onEdit={(memory, text) =>
                        act(() => updateMemory(host, selected, memory.id, text))
                      }
                      onDelete={(memory) =>
                        void act(() => deleteMemory(host, selected, memory.id))
                      }
                      busy={busy}
                      reportDirty={reportDirty}
                    />
                  ) : panel === 'graph' ? (
                    <MemoryGraph
                      memories={memories}
                      totalFacts={total}
                      onShowFacts={() => setPanel('memories')}
                      onPin={(memory: MemoryItem) =>
                        void act(() =>
                          pinMemory(host, selected, memory.id, !memory.pinned),
                        )
                      }
                      onDelete={(memory) =>
                        void act(() => deleteMemory(host, selected, memory.id))
                      }
                      busy={busy}
                    />
                  ) : panel === 'rules' ? (
                    <RulesPanel
                      rules={rules}
                      onSet={async (name, content, expected) => {
                        let saved = ''
                        const ok = await act(async () => {
                          saved = await saveRule(
                            host,
                            selected,
                            name,
                            content,
                            expected,
                          )
                        })
                        return ok ? saved : null
                      }}
                      busy={busy}
                      reportDirty={reportDirty}
                    />
                  ) : (
                    <RecallPanel
                      key={selected}
                      host={host}
                      bank={selected}
                      memories={memories}
                      tags={tags}
                    />
                  )}
                </div>
              </>
            )}
          </section>
        ) : null}
      </div>
    </PageShell>
  )
}
