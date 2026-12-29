/**
 * The skills and MCP servers there are, for the on/off tables: both lists
 * read when the table opens, each on its own, so a slow or missing worker
 * holds up only its half. The servers are read again when the person comes
 * back to the window: the MCP client page opens in another one.
 */
import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useEffect,
  useState,
} from 'react'
import { listSkills, type SkillEntry } from '@/lib/backend/directory-prompts'
import { listMcpServers, type McpServerEntry } from '@/lib/backend/mcp-servers'
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { ToolKind } from '@/lib/tool-switches'

export type ToolListState = 'reading' | 'slow' | 'ready' | 'missing' | 'failed'

export interface ToolList {
  state: ToolListState
  /** Null until the list is read; from the last time while it can't be. */
  rows: readonly (SkillEntry | McpServerEntry)[] | null
}

export type ToolCatalog = Record<ToolKind, ToolList> & {
  retry: (kind: ToolKind) => void
}

const SLOW_MS = 3_000
const READING: ToolList = { state: 'reading', rows: null }
const LOAD = { skills: listSkills, servers: listMcpServers }

export function useToolCatalog(enabled: boolean): ToolCatalog {
  const [lists, setLists] = useState<Record<ToolKind, ToolList>>({
    skills: READING,
    servers: READING,
  })
  const [asked, setAsked] = useState({ skills: 0, servers: 0 })
  const { skills, servers } = asked

  // biome-ignore lint/correctness/useExhaustiveDependencies: a retry reads again
  useEffect(
    () => (enabled ? read('skills', setLists) : undefined),
    [enabled, skills],
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: a retry reads again
  useEffect(
    () => (enabled ? read('servers', setLists) : undefined),
    [enabled, servers],
  )

  const retry = useCallback(
    (kind: ToolKind) => setAsked((n) => ({ ...n, [kind]: n[kind] + 1 })),
    [],
  )
  useEffect(() => {
    if (!enabled) return
    const back = () => retry('servers')
    window.addEventListener('focus', back)
    return () => window.removeEventListener('focus', back)
  }, [enabled, retry])
  return { ...lists, retry }
}

type SetLists = Dispatch<SetStateAction<Record<ToolKind, ToolList>>>

function read(kind: ToolKind, setLists: SetLists): () => void {
  let alive = true
  // A list that was read stays until the next one is. That it could not be
  // read again shows beside it, that it is being read again doesn't.
  const set = ({ state, rows }: ToolList) => {
    if (!alive) return
    setLists((lists) => {
      const kept = lists[kind].rows
      const waits = state === 'reading' || state === 'slow'
      if (kept && waits) return lists
      return { ...lists, [kind]: { state, rows: rows ?? kept } }
    })
  }
  set(READING)
  const slow = setTimeout(() => set({ state: 'slow', rows: null }), SLOW_MS)
  void (async () => {
    try {
      set({ state: 'ready', rows: await LOAD[kind](await getIiiClient()) })
    } catch (err) {
      const state = isFunctionNotFound(err) ? 'missing' : 'failed'
      set({ state, rows: null })
    } finally {
      clearTimeout(slow)
    }
  })()
  return () => {
    alive = false
    clearTimeout(slow)
  }
}
