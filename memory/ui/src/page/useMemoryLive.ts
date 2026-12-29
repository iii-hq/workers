import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useRef, useState } from 'react'
import {
  listBanks,
  listMemories,
  listRules,
  listTags,
  MEMORIES_PAGE_SIZE,
  type MemoryBank,
  type MemoryItem,
  type MemoryRule,
  parseMemory,
} from './memory-data'

/** Per-tab handler id (the host namespaces it `::<browserId>`). */
const EVENTS_FN = 'iii::memory-ui::events'
const MEMORY_CHANGE_FUNCTIONS = [
  'memory::on-item-changed',
  'memory::on-bank-changed',
] as const

interface MemorySnapshot {
  query: string
  memories: MemoryItem[]
  total: number
  rules: MemoryRule[]
  tags: { tag: string; count: number }[]
}

const EMPTY: MemorySnapshot = {
  query: '',
  memories: [],
  total: 0,
  rules: [],
  tags: [],
}

export interface MemoryLive extends Omit<MemorySnapshot, 'query'> {
  banks: MemoryBank[]
  fresh: boolean
  selected: string | null
  setSelected: (bank: string) => void
  offset: number
  setOffset: (next: number) => void
  pageSize: number
  includeSuperseded: boolean
  setIncludeSuperseded: (next: boolean) => void
  /** Active tag filter (null = all). */
  tag: string | null
  setTag: (next: string | null) => void
  loading: boolean
  error: string | null
  /** True while updates arrive through the live observers. */
  live: boolean
  refresh: () => void
}

// Only an edit to a known live row in the complete list can leave all counts intact.
export function applyEdit(data: MemorySnapshot, event: unknown, bank: string | null) {
  const change = event as { event_type?: string; bank?: string; memory?: unknown } | null
  if (change?.event_type !== 'updated' || change.bank !== bank || data.total !== data.memories.length) return
  const row = change.memory as Partial<MemoryItem> | null
  if (typeof row?.pinned !== 'boolean' || !Array.isArray(row.tags)) return
  const next = parseMemory(row)
  if (!next || next.invalid_at != null || !next.revision) return
  const old = data.memories.find((item) => item.id === next.id)
  if (!old || old.invalid_at != null) return
  if (next.revision <= old.revision) return data
  if (next.pinned !== old.pinned || JSON.stringify(next.tags) !== JSON.stringify(old.tags)) return
  const memories = data.memories.map((item) => (item === old ? next : item))
  memories.sort((a, b) => b.updated_at - a.updated_at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
  return { ...data, memories }
}

export function useMemoryLive(host: Host, panel: string): MemoryLive {
  const [selected, setSelected] = useState<string | null>(null)
  const [offset, setOffset] = useState(0)
  const [includeSuperseded, setIncludeSuperseded] = useState(false)
  const [tag, setTag] = useState<string | null>(null)

  const overview = useWorkerLive({
    iii: host.iii,
    sources: MEMORY_CHANGE_FUNCTIONS,
    handlerId: EVENTS_FN,
    remember: ['memory::bank::list', 'counts'],
    fetch: async () =>
      (await listBanks(host)).map(({ name, memories, pinned, rules }) => ({ name, memories, pinned, rules, description: '' })),
  })
  const banks = overview.data
  useEffect(() => {
    if (!overview.fresh || !banks || banks.some((bank) => bank.name === selected)) return
    setSelected(banks.find((b) => b.name === 'main')?.name ?? banks[0]?.name ?? null)
  }, [banks, overview.fresh, selected])

  const query = JSON.stringify([selected, panel, offset, MEMORIES_PAGE_SIZE, includeSuperseded, tag])
  const remember = panel === 'memories' && selected !== null
  const detail = useWorkerLive<MemorySnapshot>({
    iii: host.iii,
    sources: selected
      ? MEMORY_CHANGE_FUNCTIONS.map((function_id) => ({ function_id, filters: { 'input.bank': { $eq: selected } } }))
      : [],
    handlerId: 'iii::memory-ui::bank',
    // Only remember the visible list. Rules are files and preview has its own inputs.
    remember: remember ? ['memory::list', 'memory::tags', query] : undefined,
    fetch: async () => {
      if (!selected) return { ...EMPTY, query }
      if (panel === 'rules') return { ...EMPTY, query, rules: await listRules(host, selected) }
      const [page, tags] = await Promise.all([
        listMemories(host, selected, includeSuperseded, offset, MEMORIES_PAGE_SIZE, tag),
        listTags(host, selected),
      ])
      return { ...EMPTY, query, ...page, tags }
    },
    onEvent: (data, event) => {
      if (data.query !== query || offset || tag || includeSuperseded) return
      return applyEdit(data, event, selected)
    },
  })
  // A change between two unremembered reads has no hook key to change.
  const last = useRef({ query, remember })
  const reload = detail.refresh
  useEffect(() => {
    if (!remember && !last.current.remember && last.current.query !== query) reload()
    last.current = { query, remember }
  }, [query, remember, reload])
  const data = detail.data?.query === query ? detail.data : null
  const refresh = useCallback(() => {
    overview.refresh()
    reload()
  }, [overview.refresh, reload])

  const selectBank = useCallback((bank: string) => {
    setOffset(0)
    setTag(null)
    setSelected(bank)
  }, [])
  const setTagReset = useCallback((next: string | null) => {
    setOffset(0)
    setTag(next)
  }, [])
  const setIncludeSupersededReset = useCallback((next: boolean) => {
    setOffset(0)
    setIncludeSuperseded(next)
  }, [])

  return {
    ...(data ?? EMPTY),
    banks: banks ?? [],
    selected,
    setSelected: selectBank,
    offset,
    setOffset,
    pageSize: MEMORIES_PAGE_SIZE,
    includeSuperseded,
    setIncludeSuperseded: setIncludeSupersededReset,
    tag,
    setTag: setTagReset,
    fresh: overview.fresh && (!selected || (detail.fresh && !!data)),
    loading: overview.loading || detail.loading,
    error: overview.error ?? detail.error,
    live: overview.live && (!selected || detail.live),
    refresh,
  }
}
