import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { KeptView } from './kept-view'
import {
  listBanks,
  listMemories,
  listRules,
  listTags,
  MEMORIES_PAGE_SIZE,
  type MemoryBank,
  type MemoryItem,
  type MemoryRule,
} from './memory-data'

/**
 * Live state for the memory page: banks + the selected bank's memories and
 * rules, re-read on every call of the memory worker's two change functions
 * (`memory::on-item-changed`, `memory::on-bank-changed`) through the shared
 * `useWorkerLive` (tab-scoped observers, re-read on tab focus while they are
 * unavailable). The selection/page/filter live here so a change re-runs the
 * fetch; the function ids are verbatim from the console.
 */

/** Per-tab handler id (the host namespaces it `::<browserId>`). */
const EVENTS_FN = 'iii::memory-ui::events'
const MEMORY_CHANGE_FUNCTIONS = [
  'memory::on-item-changed',
  'memory::on-bank-changed',
] as const

interface MemorySnapshot {
  banks: MemoryBank[]
  memories: MemoryItem[]
  total: number
  rules: MemoryRule[]
  tags: { tag: string; count: number }[]
}

const EMPTY: MemorySnapshot = {
  banks: [],
  memories: [],
  total: 0,
  rules: [],
  tags: [],
}

export interface MemoryLive extends MemorySnapshot {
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

export function useMemoryLive(
  host: Host,
  /** Where the page was left. */
  left: KeptView,
  /** The open bank is gone, and another one is shown instead. */
  onGone: () => void,
): MemoryLive {
  const [selected, setSelected] = useState(left.bank)
  const selectedRef = useRef(selected)
  selectedRef.current = selected
  const [offset, setOffset] = useState(0)
  const [includeSuperseded, setIncludeSuperseded] = useState(left.includeSuperseded)
  const [tag, setTag] = useState(left.tag)

  const { data, loading, error, live, refresh } = useWorkerLive<MemorySnapshot>({
    iii: host.iii,
    sources: MEMORY_CHANGE_FUNCTIONS,
    handlerId: EVENTS_FN,
    fetch: async () => {
      const banks = await listBanks(host)
      // Keep the selection stable across refreshes; adopt a sensible
      // default on first load (prefer `main`, else the first bank).
      let bank = selected
      const gone = bank !== null && !banks.some((b) => b.name === bank)
      if (!bank || gone) {
        const next =
          banks.find((b) => b.name === 'main')?.name ?? banks[0]?.name ?? null
        // Unless one was opened while the list was on its way.
        if (selectedRef.current === selected) {
          setSelected(next)
          if (gone) {
            setTag(null)
            setOffset(0)
            onGone()
          }
        }
        bank = next
      }
      if (!bank) return { ...EMPTY, banks }
      const [page, rules, tags] = await Promise.all([
        listMemories(
          host,
          bank,
          includeSuperseded,
          gone ? 0 : offset,
          MEMORIES_PAGE_SIZE,
          gone ? null : tag,
        ),
        listRules(host, bank),
        listTags(host, bank),
      ])
      return { banks, memories: page.memories, total: page.total, rules, tags }
    },
  })

  // A selection/page/filter change re-runs the fetch (the mount fetch is
  // the hook's own).
  const mounted = useRef(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: the deps are the fetch inputs, not read here
  useEffect(() => {
    if (mounted.current) refresh()
    mounted.current = true
  }, [selected, includeSuperseded, offset, tag, refresh])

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
    selected,
    setSelected: selectBank,
    offset,
    setOffset,
    pageSize: MEMORIES_PAGE_SIZE,
    includeSuperseded,
    setIncludeSuperseded: setIncludeSupersededReset,
    tag,
    setTag: setTagReset,
    loading,
    error,
    live,
    refresh,
  }
}
