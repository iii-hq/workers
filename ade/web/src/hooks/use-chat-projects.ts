/**
 * The Chat's projects for the whole tab (chat-projects §1.4): one store fed by
 * `harness::projects::list {version: 2}` and kept current by
 * `harness::projects::on-changed`, read with `useSyncExternalStore`.
 *
 * The store wakes only when the engine has projects
 * (`ChatCapabilities.projects`) and a component asks for them; without them
 * it stays empty and nothing is called. An event carries the new revision:
 * the store re-lists (after a short settle that folds a burst into one read)
 * and keeps a list only when its revision is not older than the one held.
 *
 * How far a clone is comes with the event itself, up to twice a second. That
 * goes into the project held here, and nothing is listed again for it. What
 * was told while the connection was away went past, so the list is read when it
 * is back, and once when a clone has gone quiet.
 */
import { useEffect, useMemo, useSyncExternalStore } from 'react'
import {
  CLONE_STALLED_AFTER_MS,
  newerClone,
  projectClonePhase,
} from '@/lib/backend/project-clone-status'
import {
  type ChatProject,
  listProjects,
  PROJECTS_CHANGED_FUNCTION_ID,
  type ProjectList,
  parseProjectChange,
} from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'

export interface ChatProjectsState {
  /** The first list has answered. */
  loaded: boolean
  revision: number
  projects: readonly ChatProject[]
  error: string | null
}

const EMPTY: ChatProjectsState = {
  loaded: false,
  revision: -1,
  projects: [],
  error: null,
}

const WATCH_FN = 'ade::chat-projects-watch'
const SETTLE_MS = 150

let state: ChatProjectsState = EMPTY
let active = false
let stopWatch: (() => void) | null = null
let settle: ReturnType<typeof setTimeout> | null = null
let seq = 0
const listeners = new Set<() => void>()

/** What was last heard of the clones that run, and the timer since then. */
let heardOfClones = ''
let quiet: ReturnType<typeof setTimeout> | null = null

function emit(): void {
  watchQuietClones()
  for (const listener of listeners) listener()
}

/** One more look after a silence, not one after the other. */
function watchQuietClones(): void {
  const heard = state.projects
    .flatMap(({ id, clone }) =>
      clone && projectClonePhase(clone) === 'running'
        ? [`${id}:${clone.id}:${clone.started_at}:${clone.revision}`]
        : [],
    )
    .join()
  if (heard === heardOfClones) return
  heardOfClones = heard
  if (quiet) clearTimeout(quiet)
  quiet =
    active && heard
      ? setTimeout(() => {
          quiet = null
          void refreshChatProjects()
        }, CLONE_STALLED_AFTER_MS)
      : null
}

/** Keep `list` unless the store already holds a newer revision. */
export function applyProjectList(list: ProjectList): void {
  if (state.loaded && list.revision < state.revision) return
  const held = new Map(state.projects.map((p) => [p.id, p.clone]))
  state = {
    loaded: true,
    revision: list.revision,
    projects: list.projects.map((project) => {
      const clone = newerClone(held.get(project.id), project.clone)
      return clone === project.clone ? project : { ...project, clone }
    }),
    error: null,
  }
  emit()
}

/**
 * Put one project in the store: what a write answered, so that whoever opens
 * it next finds it here. The event of the same write brings the whole list.
 * Of its clone the newer status stays, and one that is done stays done.
 */
export function applyProject(project: ChatProject): void {
  const at = state.projects.findIndex((held) => held.id === project.id)
  const projects = [...state.projects]
  if (at === -1) projects.push(project)
  else {
    const held = projects[at].clone
    projects[at] = {
      ...project,
      clone: held && newerClone(held, project.clone),
    }
  }
  state = { ...state, projects }
  emit()
}

/** An event's news of a clone. False when the list has to be read for it. */
function applyCloneProgress(event: unknown): boolean {
  const change = parseProjectChange(event)
  if (!change?.clone || change.change !== 'updated') return false
  if (!state.loaded || change.revision > state.revision) return false
  const project = state.projects.find((held) => held.id === change.project_id)
  // One that is done here already, or was never being cloned, is read anew.
  if (!project?.clone) return false
  const clone = newerClone(project.clone, change.clone)
  if (clone !== project.clone) applyProject({ ...project, clone })
  return true
}

/** Read the list now (after a write, or on an event). */
export async function refreshChatProjects(): Promise<void> {
  if (!active) return
  const mine = ++seq
  try {
    const list = await listProjects()
    if (mine === seq || list.revision > state.revision) applyProjectList(list)
  } catch (err) {
    if (mine !== seq) return
    state = {
      ...state,
      loaded: true,
      error: err instanceof Error ? err.message : String(err),
    }
    emit()
  }
}

function scheduleRefresh(): void {
  if (settle) clearTimeout(settle)
  settle = setTimeout(() => {
    settle = null
    void refreshChatProjects()
  }, SETTLE_MS)
}

function start(): void {
  if (active) return
  active = true
  void refreshChatProjects()
  let cancelled = false
  let off: (() => void)[] = []
  stopWatch = () => {
    cancelled = true
    for (const dispose of off) dispose()
    off = []
  }
  void (async () => {
    try {
      const client = await getIiiClient()
      if (cancelled) return
      const localFnId = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      off.push(
        client.on(localFnId, (event: unknown) => {
          if (!applyCloneProgress(event)) scheduleRefresh()
        }),
      )
      off.push(
        client.observe(
          PROJECTS_CHANGED_FUNCTION_ID,
          `${localFnId}::${client.browserId}`,
        ),
      )
      let wasConnected = true
      off.push(
        client.addConnectionStateListener((connection) => {
          if (connection === 'connected' && !wasConnected) scheduleRefresh()
          wasConnected = connection === 'connected'
        }),
      )
    } catch {
      // The list still answered (or will on the next start).
    }
  })()
}

function stop(): void {
  if (!active) return
  active = false
  stopWatch?.()
  stopWatch = null
  if (settle) clearTimeout(settle)
  settle = null
  seq++
  state = EMPTY
  emit()
}

export function getChatProjectsState(): ChatProjectsState {
  return state
}

export function subscribeChatProjects(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/**
 * The projects, when the engine has them. `enabled` is false on mock and
 * Storybook backends (stories seed the store with `seedChatProjectsForTests`).
 */
export function useChatProjects(enabled = true): ChatProjectsState & {
  available: boolean
} {
  const caps = useChatCapabilities(enabled)
  const available = caps.projects
  useEffect(() => {
    if (!enabled) return
    if (available) start()
    else if (caps.loaded) stop()
  }, [enabled, available, caps.loaded])
  const current = useSyncExternalStore(
    subscribeChatProjects,
    getChatProjectsState,
    getChatProjectsState,
  )
  return useMemo(() => ({ ...current, available }), [current, available])
}

/** Tests and stories: put a list in the store, or empty it with null. */
export function seedChatProjectsForTests(
  projects: readonly ChatProject[] | null,
  revision = 1,
  error: string | null = null,
): void {
  if (projects === null) {
    stop()
    state = EMPTY
    emit()
    return
  }
  state = { loaded: true, revision, projects, error }
  emit()
}
