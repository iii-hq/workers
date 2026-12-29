import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { createContext, useContext, useEffect, useMemo, useState } from 'react'
import { applyRead, upsertSummary, type Write } from './board-state'
import { api, type BoardData, CHANGE_FN, PLAN_CHANGED_EVENT, summarizeTicket, type TicketSummary } from './shared'

export const BoardFresh = createContext(false)
export const useBoardFresh = () => useContext(BoardFresh)

let instance = 0

/** Only a card edit leaves all the worker's project, release and column counts alone. */
export function editCard(board: BoardData, event: unknown): BoardData | undefined {
  const change = event as { event?: string; ticket?: TicketSummary } | null
  const row = change?.ticket
  if (!row || typeof row.comment_count !== 'number' || !Number.isFinite(Date.parse(row.updated_at))) return
  const column = board.columns.find((column) => column.id === row.status)
  const previous = column?.tickets.find((ticket) => ticket.id === row.id)
  if (!previous) return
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
      archived_at, status, total, done, counts }) => ({
      id, name, description, lead, color, repos, source_label, created_at, updated_at, archived_at, status, total, done, counts,
    })),
    releases: releases.map(({ id, name, description, target_at, released_at, source_label, created_at, updated_at,
      status, total, done, counts, reopened, projects }) => ({
      id, name, description, target_at, released_at, source_label, created_at, updated_at, status, total, done, counts, reopened, projects,
    })),
  }
}

export function useLiveBoard(host: Host) {
  const [handlerId] = useState(() => `iii::kanban-ui::board-${++instance}`)
  // The read is always the whole board. Scope, saved views and search filter it locally.
  const live = useWorkerLive({
    iii: host.iii,
    handlerId,
    sources: [{ function_id: CHANGE_FN, args: { ticket: 'summary' } }],
    remember: ['kanban::board::get', {}],
    fetch: async () => shownBoard(await api.board(host.iii)),
    onEvent: editCard,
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
  return live
}

/** Keep guesses and write replies local to this pane, outside the remembered board. */
export function useBoardEdits(board: BoardData | null) {
  const [moves, setMoves] = useState<TicketSummary[]>([])
  const [writes, setWrites] = useState<Write[]>([])
  const asOf = board?.as_of ?? board?.updated_at
  useEffect(() => {
    setWrites((rows) => (asOf ? rows.filter(({ summary }) => Date.parse(summary.updated_at) > Date.parse(asOf)) : []))
  }, [asOf])
  const data = useMemo(() => {
    if (!board) return null
    const newer = writes.filter(({ summary }) => Date.parse(summary.updated_at) > Date.parse(asOf ?? ''))
    let next = newer.length ? applyRead(board, newer, new Map()) : board
    for (const move of moves) next = { ...next, columns: upsertSummary(next.columns, move, true) }
    return next
  }, [board, asOf, writes, moves])
  return { data, setMoves, setWrites }
}
