import { AppWindow, PanelRightClose, Plus } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { PaneSplitMenu } from '@/components/workspace/PaneSplitMenu'
import { PaneTabStrip } from '@/components/workspace/PaneTabStrip'
import type { ScreenOption } from '@/components/workspace/use-screen-options'
import {
  activeRowTab,
  type LentByPage,
  looksTheSame,
  rowMove,
  rowTabs,
  wasLastTab,
} from '@/lib/lent-tabs'
import { paneRootOf } from '@/lib/pane-focus'
import type { PaneTab } from '@/lib/pane-tabs'
import { screenLabel } from '@/lib/workspace-tabs'
import type { LentTabs } from '@/types/injectable-ui'

/** What the pages of one panel lend to its row. */
export function useLentTabs(): {
  lent: LentByPage
  lend: (pageTabId: string, tabs: LentTabs | null) => void
} {
  const [lent, setLent] = useState<LentByPage>(new Map())
  const latestRef = useRef(new Map<string, LentTabs>())
  const lend = useCallback((pageTabId: string, tabs: LentTabs | null) => {
    const latest = latestRef.current
    if (tabs) latest.set(pageTabId, tabs)
    else latest.delete(pageTabId)
    setLent((current) => {
      const shown = current.get(pageTabId)
      if (tabs ? shown && looksTheSame(shown, tabs) : !shown) return current
      const next = new Map(current)
      if (!tabs) next.delete(pageTabId)
      else
        // What is pressed goes to what the page gave last.
        next.set(pageTabId, {
          ...tabs,
          onSelect: (id) => latest.get(pageTabId)?.onSelect(id),
          onClose: async (id) =>
            (await latest.get(pageTabId)?.onClose(id)) ?? false,
          onMove:
            tabs.onMove &&
            ((...move) => latest.get(pageTabId)?.onMove?.(...move)),
          onKeep: tabs.onKeep && ((id) => latest.get(pageTabId)?.onKeep?.(id)),
          onRename:
            tabs.onRename &&
            ((...name) => latest.get(pageTabId)?.onRename?.(...name)),
          menu: tabs.menu && ((id) => latest.get(pageTabId)?.menu?.(id) ?? []),
          onNew: tabs.onNew && {
            label: tabs.onNew.label,
            run: () => latest.get(pageTabId)?.onNew?.run(),
          },
        })
      return next
    })
  }, [])
  return { lent, lend }
}

interface PaneRowProps {
  /** The panel's pages, and the one in front. */
  pages: readonly PaneTab[]
  front: string
  lent: LentByPage
  screenOptions: readonly ScreenOption[]
  extPageTitles: ReadonlyMap<string, string>
  onActivate: (pageTabId: string) => void
  onClosePage: (pageTabId: string) => void
  onClosePane: () => void
  onMove: (from: number, to: number) => void
}

/**
 * The row above a panel's page: a tab for each page, or the tabs a page lends
 * in its place. A panel with one page that lends none has a header of its own
 * and no row.
 */
export function PaneRow({
  pages,
  front,
  lent,
  screenOptions,
  extPageTitles,
  onActivate,
  onClosePage,
  onClosePane,
  onMove,
}: PaneRowProps) {
  // A page may ask before it closes a tab: the panel may have changed by then.
  const nowRef = useRef({ pages, lent, onClosePage })
  nowRef.current = { pages, lent, onClosePage }
  const row = rowTabs(pages, lent)
  const shown = activeRowTab(row, front, lent)
  // A click on a lent tab is for what it shows: once the page shows it, the
  // focus goes on to the page's `data-autofocus`, if it has one.
  const [pointedAt, setPointedAt] = useState<string>()
  useEffect(() => {
    if (!pointedAt) return
    const tab = document.activeElement
    const waits = tab instanceof HTMLElement && tab.dataset.rowTab === pointedAt
    if (waits && shown !== pointedAt) return
    setPointedAt(undefined)
    if (waits)
      paneRootOf(tab)
        ?.querySelector<HTMLElement>('[data-pane-tab-shown] [data-autofocus]')
        ?.focus({ preventScroll: true })
  }, [pointedAt, shown])
  if (pages.length < 2 && !pages.some(({ id }) => lent.has(id))) return null

  const find = (key: string) => row.find((tab) => tab.key === key)
  const activate = (key: string, intoPage = false) => {
    const tab = find(key)
    if (!tab) return
    setPointedAt(intoPage && tab.lent ? key : undefined)
    if (tab.lent) lent.get(tab.page)?.onSelect(tab.lent.id)
    if (tab.page !== front) onActivate(tab.page)
  }
  const close = async (key: string) => {
    const tab = find(key)
    if (!tab) return
    const before = lent.get(tab.page)
    if (!tab.lent || !before) return onClosePage(tab.page)
    const { id } = tab.lent
    const closed = await before.onClose(id).catch(() => false)
    const now = nowRef.current
    if (!closed || !now.pages.some((page) => page.id === tab.page)) return
    if (wasLastTab(before, now.lent.get(tab.page), id))
      now.onClosePage(tab.page)
  }
  const move = (from: number, to: number) => {
    const moved = rowMove(row, from, to)
    if (!moved) return
    if ('from' in moved) onMove(moved.from, moved.to)
    else lent.get(moved.page)?.onMove?.(moved.lentId, moved.beforeId)
  }
  const inFront = lent.get(front)
  return (
    <PaneTabStrip
      tabs={row.map(({ key, page, lent: tab }) => {
        const screen = pages.find(({ id }) => id === page)?.screen ?? ''
        const option = screenOptions.find(({ value }) => value === screen)
        return {
          id: key,
          pageTabId: page,
          label:
            tab?.title || option?.label || screenLabel(screen, extPageTitles),
          icon: option?.icon ?? AppWindow,
          lent: tab,
        }
      })}
      activeId={shown ?? front}
      onActivate={activate}
      onClose={(key) => void close(key)}
      onMove={move}
      onKeep={(key) => {
        const tab = find(key)
        if (tab?.lent?.preview) lent.get(tab.page)?.onKeep?.(tab.lent.id)
      }}
      canRename={(key) => {
        const tab = find(key)
        return !!tab?.lent && !!lent.get(tab.page)?.onRename
      }}
      onRename={(key, title) => {
        const tab = find(key)
        if (tab?.lent) lent.get(tab.page)?.onRename?.(tab.lent.id, title)
      }}
      menuOf={(key) => {
        const tab = find(key)
        return (tab?.lent && lent.get(tab.page)?.menu?.(tab.lent.id)) ?? []
      }}
      end={
        // A page that lends its tabs has no header of its own for these.
        inFront ? (
          <>
            {inFront.onNew ? (
              <IconButton
                label={inFront.onNew.label}
                tooltipSide="bottom"
                onClick={inFront.onNew.run}
              >
                <Plus aria-hidden className="size-4" />
              </IconButton>
            ) : null}
            <PaneSplitMenu />
            <IconButton
              label="Close panel"
              tooltipSide="bottom"
              onClick={onClosePane}
            >
              <PanelRightClose aria-hidden className="size-4" />
            </IconButton>
          </>
        ) : null
      }
    />
  )
}
