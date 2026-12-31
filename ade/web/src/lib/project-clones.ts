/**
 * Clones as the console shows them: which project a chat waits for, since when
 * nothing was heard, and which clones have their progress in the corner.
 *
 * The rules for the corner are T3 Code's (apps/web/src/state/projectClones.ts
 * at 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: whether a chat shows a clone is told by its banner, and silence is counted
 * here instead of by the server.
 */
import { useEffect, useState, useSyncExternalStore } from 'react'
import type { ProjectClone } from '@/lib/backend/project-clone-status'
import type { ChatProject } from '@/lib/backend/projects'
import { NO_PROJECT, projectOf } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'

/** The project a chat works in: the one it was put in, else its folder's. */
export function projectOfChat(
  chat: Pick<Conversation, 'projectId' | 'workingDir'>,
  projects: readonly ChatProject[],
): ChatProject | null {
  if (chat.projectId === NO_PROJECT) return null
  return (
    projects.find((project) => project.id === chat.projectId) ??
    projectOf(chat.workingDir, projects)
  )
}

/* ── since when nothing was heard ── */

/** By this window's clock: the engine's can be another one. */
const heard = new Map<string, { mark: string; at: number }>()

/** Since it began to run, or since this window last heard something new. */
export function cloneQuietMs(clone: ProjectClone): number {
  if (clone.state !== 'running') return 0
  // Another attempt can come to a revision an earlier one had.
  const mark = `${clone.started_at}:${clone.revision}`
  const held = heard.get(clone.id)
  if (held?.mark === mark) return Date.now() - held.at
  heard.set(clone.id, { mark, at: Date.now() })
  return 0
}

const TICK_MS = 5_000

/** Draws again every few seconds while `running`: silence has no event. */
export function useCloneClock(running: boolean): number {
  const [tick, setTick] = useState(0)
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => setTick((n) => n + 1), TICK_MS)
    return () => window.clearInterval(timer)
  }, [running])
  return tick
}

/* ── the corner ── */

/** Chats on screen, by the project whose clone they show. */
const viewed = new Map<string, number>()
const silencedCloneToasts = new Set<string>()
let holds = 0
let version = 0
const listeners = new Set<() => void>()

function changed(): void {
  version += 1
  for (const listener of listeners) listener()
}

/** While a chat of this project is on screen, its banner tells it all. */
export function viewProjectClone(projectId: string): () => void {
  viewed.set(projectId, (viewed.get(projectId) ?? 0) + 1)
  changed()
  return () => {
    const left = (viewed.get(projectId) ?? 1) - 1
    if (left > 0) viewed.set(projectId, left)
    else viewed.delete(projectId)
    changed()
  }
}

export function isViewingProjectClone(projectId: string): boolean {
  return viewed.has(projectId)
}

/** Defers toasts for a newly requested project until its start reply is handled. */
export function holdProjectCloneToasts(): () => void {
  holds += 1
  changed()
  let held = true
  return () => {
    if (!held) return
    held = false
    holds -= 1
    changed()
  }
}

export function areNewCloneToastsHeld(): boolean {
  return holds > 0
}

/**
 * Keeps a clone's progress out of toasts once the user is looking at its
 * project, whose composer shows the same progress. Failures still toast
 * whenever the project is not on screen.
 */
export function silenceProjectCloneToasts(projectId: string): void {
  silencedCloneToasts.add(projectId)
}

export function unsilenceProjectCloneToasts(projectId: string): void {
  silencedCloneToasts.delete(projectId)
}

export function isProjectCloneToastSilenced(projectId: string): boolean {
  return silencedCloneToasts.has(projectId)
}

/** Changes whenever one of the answers above can be another one. */
export function useProjectCloneToastRules(): number {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => version,
    () => version,
  )
}

/** Tests: forget the clones of the test before. */
export function resetProjectClonesForTests(): void {
  heard.clear()
  silencedCloneToasts.clear()
}
