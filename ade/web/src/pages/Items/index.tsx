import { usePaneState } from '@iii-dev/console-ui/hooks'
import { CircleDot, GitPullRequest, RefreshCw } from '@iii-workers/icons'
import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useRef } from 'react'
import { EmptyState } from '@/components/ui/EmptyState'
import { IconButton } from '@/components/ui/IconButton'
import {
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
} from '@/components/ui/PageChrome'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import { cn } from '@/lib/utils'
import { lookAgain } from './api/fresh'
import { useItemSources, useItemWorkers, useReadAfterDrop } from './api/queries'
import { useWanted } from './beside'
import { ItemDetail } from './detail/ItemDetail'
import type { OpenItem } from './list/address'
import { ItemsList } from './list/ItemsList'
import type { ItemKind } from './types'

/** Below this width an open item takes the list's place. */
const NARROW = 860

const PAGES = {
  pull_request: { title: 'Pull requests', icon: GitPullRequest },
  issue: { title: 'Issues', icon: CircleDot },
} as const

export interface ItemsPageProps {
  kind: ItemKind
  visible: boolean
  paneId: string
  onRequestClose: () => void
}

/**
 * The pull requests page and the issues page: what is open on every service a
 * worker has lists for, and beside it the one somebody picked. The way into
 * this folder, with `beside.tsx` for whoever opens an item from elsewhere.
 */
export default function ItemsPage({
  kind,
  visible,
  paneId,
  onRequestClose,
}: ItemsPageProps) {
  const queries = useQueryClient()
  const { workers, isPending, error, refetch } = useItemWorkers()
  const {
    sources,
    failed,
    isPending: readsSources,
    watching,
  } = useItemSources(kind, workers, visible)
  useReadAfterDrop()
  const reading = useIsFetching({ queryKey: ['items'] }) > 0
  const [open, setOpen] = usePaneState<OpenItem | null>(
    `items:${kind}:${paneId}`,
    null,
  )
  useWanted(kind, visible, setOpen)
  const [shellRef, narrow] = useContainerNarrow(NARROW)
  const { title, icon: Icon } = PAGES[kind]

  // In a narrow pane the item takes the list's place, and the other way round:
  // the keyboard goes along instead of staying on something hidden.
  const place = useRef<HTMLDivElement>(null)
  const keepShell = useCallback(
    (node: HTMLDivElement | null) => {
      place.current = node
      shellRef(node)
    },
    [shellRef],
  )
  // The same all along: a move takes nothing away that somebody is at.
  const openId = open ? (open.openedAs ?? open.id) : null
  const before = useRef(openId)
  /** Of the item that was closed; the row may still have its older `id`. */
  const closedRow = useRef<HTMLElement | null>(null)
  useEffect(() => {
    if (before.current === openId) return
    before.current = openId
    const next = !openId
      ? closedRow.current
      : narrow
        ? place.current?.querySelector<HTMLElement>('[data-item-pane]')
        : null
    next?.focus({ preventScroll: true })
  }, [openId, narrow])

  return (
    <PageShell ref={keepShell}>
      <PageHeader
        icon={<Icon />}
        title={title}
        actions={
          <IconButton
            label="Look again"
            disabled={reading || workers.length === 0}
            onClick={() => void lookAgain(queries, ['items'])}
          >
            <RefreshCw className={cn(reading && 'motion-safe:animate-spin')} />
          </IconButton>
        }
        onClose={onRequestClose}
      />
      <PageBody>
        {workers.length === 0 ? (
          <PageMain>
            {isPending ? null : error ? (
              <EmptyState
                title="Could not ask which services are connected"
                description={error.message}
                action={{ label: 'Try again', onClick: () => void refetch() }}
              />
            ) : (
              <EmptyState
                icon={Icon}
                title="No service offers this list yet"
                description="It comes with the worker of a service such as GitHub. Install one, or update the one you have."
              />
            )}
          </PageMain>
        ) : (
          <>
            {/* Kept while an item covers it: its place and its filters. */}
            <PageMain
              className={cn(
                open && (narrow ? 'hidden' : 'max-w-120 min-w-80 basis-2/5'),
              )}
            >
              <ItemsList
                kind={kind}
                workers={workers}
                sources={sources}
                sourceProblems={failed}
                watching={watching.list}
                readsSources={readsSources}
                visible={visible && !(open && narrow)}
                selected={open}
                onSelect={setOpen}
              />
            </PageMain>
            {open ? (
              <PageMain
                data-item-pane=""
                tabIndex={-1}
                aria-label={
                  open.row ? `${open.row.label} ${open.row.title}` : 'Item'
                }
              >
                <ItemDetail
                  key={openId}
                  worker={open.worker}
                  id={open.id}
                  row={open.row}
                  url={open.url}
                  visible={visible}
                  onMoved={(row) =>
                    setOpen({
                      worker: row.worker,
                      id: row.id,
                      row,
                      openedAs: open.openedAs ?? open.id,
                    })
                  }
                  onClose={() => {
                    closedRow.current =
                      place.current?.querySelector<HTMLElement>(
                        '[data-item-id][aria-current]',
                      ) ?? null
                    setOpen(null)
                  }}
                />
              </PageMain>
            ) : null}
          </>
        )}
      </PageBody>
    </PageShell>
  )
}
