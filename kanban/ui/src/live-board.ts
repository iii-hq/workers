import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useEffect, useMemo, useState } from 'react'
import { applyRead, upsertSummary, type Write } from './board-state'
import { concerns, useBoardFresh } from './page-state'
import { api, type BoardData, CHANGE_FN, type ChangeEvent, PLAN_CHANGED_EVENT, summarizeTicket, type TicketSummary } from './shared'
import { useBoards } from './team/boards'

export { BoardFresh, useBoardFresh } from './page-state'

const events = [
  'ticket.created', 'ticket.updated', 'ticket.moved', 'ticket.deleted', 'ticket.restored',
  'comment.created', 'config.updated', 'plan.updated',
]

let instance = 0

/** Only a card edit leaves all the worker's project, release and column counts alone. */
export function editCard(board: BoardData, event: unknown): BoardData | undefined {
  const change = event as { event?: string; ticket?: TicketSummary } | null
  const row = change?.ticket
  if (!row || typeof row.comment_count !== 'number' || !Number.isFinite(Date.parse(row.updated_at))) return
  const column = board.columns.find((column) => column.id === row.status)
  const previous = column?.tickets.find((ticket) => ticket.id === row.id)
  if (!previous) return
  if (row.project_id && !board.projects.some((project) => project.id === row.project_id)) return
  if (row.release_id && !board.releases.some((release) => release.id === row.release_id)) return
  if (Date.parse(row.updated_at) <= Date.parse(previous.updated_at)) return board
  if (
    row.deleted_at ||
    change?.event === 'ticket.moved' ||
    row.order !== previous.order ||
    row.open_questions !== previous.open_questions ||
    row.project_id !== previous.project_id ||
    row.release_id !== previous.release_id
  ) {
    return
  }
  return { ...board, columns: upsertSummary(board.columns, summarizeTicket(row)) }
}

// The worker also returns paths, milestone details and the agents' current work.
function shownBoard(board: BoardData): BoardData {
  const { columns, projects, releases, priorities, id_prefix, ticket_count, deleted_count, updated_at, as_of,
    default_status, done_status, canceled_status } = board
  return {
    priorities, id_prefix, ticket_count, deleted_count, updated_at, as_of, default_status, done_status, canceled_status,
    columns: columns.map(({ id, label, tickets }) => ({ id, label, tickets: tickets.map(summarizeTicket) })),
    projects: projects.map(({ id, name, description, lead, color, repos, source_label, created_at, updated_at,
      archived_at, moved_to, status, total, done, counts }) => ({
      id, name, description, lead, color, repos, source_label, created_at, updated_at, archived_at, moved_to, status, total, done, counts,
    })),
    releases: releases.map(({ id, name, description, target_at, released_at, source_label, created_at, updated_at,
      status, total, done, counts, reopened, projects }) => ({
      id, name, description, target_at, released_at, source_label, created_at, updated_at, status, total, done, counts, reopened, projects,
    })),
  }
}

export function useLiveBoard(host: Host) {
  const [handlerId] = useState(() => `iii::kanban-ui::board-${++instance}`)
  const settingsReady = useBoardFresh()
  const boards = useBoards()
  const which = boards?.which ?? 'local'
  const identity = boards?.identity
  // The pane wraps the client anew. Keep the list on the original client, scoped to this board.
  const live = useWorkerLive<BoardData | null>({
    iii: boards?.client ?? host.iii,
    handlerId,
    sources: [{ function_id: CHANGE_FN, args: { ticket: 'summary', events } }],
    remember: identity === undefined ? undefined : ['kanban::board::get', { board: which, identity }],
    fetch: async () => identity === undefined ? null : shownBoard(await api.board(host.iii)),
    onEvent: (board, event) => {
      if (!board || !concerns(host.iii, event as ChangeEvent)) return board
      if (!settingsReady) return
      return editCard(board, event)
    },
  })
  const { refresh } = live
  useEffect(() => {
    const visible = () => {
      if (document.visibilityState === 'visible') refresh()
    }
    window.addEventListener(PLAN_CHANGED_EVENT, refresh)
    window.addEventListener('focus', visible)
    document.addEventListener('visibilitychange', visible)
    return () => {
      window.removeEventListener(PLAN_CHANGED_EVENT, refresh)
      window.removeEventListener('focus', visible)
      document.removeEventListener('visibilitychange', visible)
    }
  }, [refresh])
  return { ...live, fresh: settingsReady && live.fresh, loading: identity === undefined || live.loading }
}

type Placement = Pick<TicketSummary, 'id' | 'status' | 'order'> &
  Partial<Pick<TicketSummary, 'release_id' | 'project_id' | 'parent_id'>>

export function placeCard(board: BoardData, move: Placement): BoardData {
  const current = board.columns.flatMap((column) => column.tickets).find((row) => row.id === move.id)
  if (!current || !board.columns.some((column) => column.id === move.status)) return board
  return { ...board, columns: upsertSummary(board.columns, { ...current, ...move }, true) }
}

/** Keep guesses and write replies local to this pane, outside the remembered board. */
export function useBoardEdits(board: BoardData | null) {
  const [moves, setMoves] = useState<Placement[]>([])
  const [writes, setWrites] = useState<Write[]>([])
  const asOf = board?.as_of ?? board?.updated_at
  useEffect(() => {
    setWrites((rows) => (asOf ? rows.filter(({ summary }) => Date.parse(summary.updated_at) > Date.parse(asOf)) : []))
  }, [asOf])
  const data = useMemo(() => {
    if (!board) return null
    const newer = writes.filter(({ summary }) => Date.parse(summary.updated_at) > Date.parse(asOf ?? ''))
    let next = newer.length ? applyRead(board, newer, new Map()) : board
    for (const move of moves) next = placeCard(next, move)
    return next
  }, [board, asOf, writes, moves])
  return { data, setMoves, setWrites }
}
