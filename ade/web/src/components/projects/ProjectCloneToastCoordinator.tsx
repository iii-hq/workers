/**
 * Clones in the corner, for whoever isn't looking at the project's chat.
 *
 * Taken from T3 Code (apps/web/src/components/ProjectCloneToastCoordinator.tsx
 * at 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the clones are in the projects the console has. One that is done has
 * none any more, so "Cloned" is said for a clone this window saw running. What
 * the person has to know of the repository is said there too.
 */
import { useEffect, useRef } from 'react'
import { stackedToast, toastManager } from '@/components/ui/Toast'
import { applyProject, useChatProjects } from '@/hooks/use-chat-projects'
import { useRemoveClonedProject } from '@/hooks/use-remove-cloned-project'
import {
  type ProjectClone,
  projectCloneError,
  projectClonePhase,
  projectCloneProgressSummary,
  repositoryNotes,
} from '@/lib/backend/project-clone-status'
import {
  projectErrorMessage,
  retryProjectClone,
  stopProjectClone,
} from '@/lib/backend/project-clones'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import {
  areNewCloneToastsHeld,
  cloneQuietMs,
  isProjectCloneToastSilenced,
  isViewingProjectClone,
  silenceProjectCloneToasts,
  unsilenceProjectCloneToasts,
  useCloneClock,
  useProjectCloneToastRules,
} from '@/lib/project-clones'

type Phase = ReturnType<typeof projectClonePhase> | 'done'

interface TrackedToast {
  readonly toastId: string | null
  readonly renderedKey: string
  readonly phase: Phase
  /** `null`: so far only the harness spoke of it, which doesn't know when. */
  readonly startedAt: number | null
}

export async function runCloneAction(
  title: string,
  action: () => Promise<ChatProject>,
): Promise<void> {
  try {
    applyProject(await action())
  } catch (error) {
    toastManager.add(
      stackedToast({
        type: 'error',
        title,
        description: projectErrorMessage(error),
      }),
    )
  }
}

export function ProjectCloneToastCoordinator({
  enabled,
  onOpenProject,
}: {
  enabled: boolean
  onOpenProject: (project: ChatProject) => void
}) {
  const { projects, loaded } = useChatProjects(enabled)
  const removeClonedProject = useRemoveClonedProject()
  const rules = useProjectCloneToastRules()
  const running = projects.some(
    ({ clone }) => clone && projectClonePhase(clone) === 'running',
  )
  const tick = useCloneClock(running)
  const toasts = useRef(new Map<string, TrackedToast>())
  const openProject = useRef(onOpenProject)
  openProject.current = onOpenProject

  // biome-ignore lint/correctness/useExhaustiveDependencies: `rules` changes when a chat of the project comes on screen or leaves it, `tick` as time passes without news.
  useEffect(() => {
    if (!loaded) return

    const closeToast = (projectId: string) => {
      const current = toasts.current.get(projectId)
      if (current?.toastId) toastManager.close(current.toastId)
      toasts.current.delete(projectId)
    }
    const showToast = (
      projectId: string,
      rendered: Omit<TrackedToast, 'toastId'>,
      options: ReturnType<typeof stackedToast>,
    ) => {
      const tracked = toasts.current.get(projectId)
      if (tracked?.toastId) {
        toastManager.update(tracked.toastId, options)
        toasts.current.set(projectId, { toastId: tracked.toastId, ...rendered })
        return
      }
      const toastId = toastManager.add({
        ...options,
        onClose: () => {
          // Closed by hand: it stays closed until there is something new to say.
          const current = toasts.current.get(projectId)
          if (current?.toastId === toastId)
            toasts.current.set(projectId, { ...current, toastId: null })
        },
      })
      toasts.current.set(projectId, { toastId, ...rendered })
    }

    const showClone = (project: ChatProject, clone: ProjectClone) => {
      const { id, name } = project
      const phase = projectClonePhase(clone)
      const viewing = isViewingProjectClone(id)
      let tracked = toasts.current.get(id)
      // Without a revision nobody but the harness speaks of it: no new attempt.
      const startedAt =
        clone.revision > 0 ? clone.started_at : (tracked?.startedAt ?? null)
      if (tracked?.startedAt === null) {
        tracked = { ...tracked, startedAt }
        toasts.current.set(id, tracked)
      }
      const rendered = { phase, startedAt, renderedKey: '' }
      if (viewing) silenceProjectCloneToasts(id)
      if (
        viewing ||
        (phase === 'running' &&
          (isProjectCloneToastSilenced(id) ||
            (!tracked && areNewCloneToastsHeld())))
      ) {
        closeToast(id)
        toasts.current.set(id, { toastId: null, ...rendered })
        return
      }
      const description =
        phase === 'running'
          ? projectCloneProgressSummary(clone, cloneQuietMs(clone))
          : phase === 'cancelled'
            ? tildePath(clone.path)
            : projectCloneError(clone)
      const renderedKey = `${phase}:${name}:${description}`
      const sameAttempt = tracked?.startedAt === startedAt
      if (sameAttempt && tracked?.renderedKey === renderedKey) return
      // One that was closed comes back only for a failure.
      if (
        tracked &&
        sameAttempt &&
        tracked.toastId === null &&
        tracked.renderedKey !== '' &&
        (tracked.phase !== 'running' || phase !== 'failed')
      )
        return

      if (phase === 'running') {
        showToast(
          id,
          { ...rendered, renderedKey },
          stackedToast({
            type: 'loading',
            title: `Cloning ${name}`,
            description,
            timeout: 0,
            actionProps: {
              children: 'Cancel',
              onClick: () =>
                void runCloneAction('Failed to cancel clone', () =>
                  stopProjectClone(id),
                ),
            },
            data: { hideCopyButton: true },
          }),
        )
        return
      }
      const cancelled = phase === 'cancelled'
      showToast(
        id,
        { ...rendered, renderedKey },
        stackedToast({
          type: cancelled ? 'info' : 'error',
          title: cancelled
            ? `Cancelled cloning ${name}`
            : `Failed to clone ${name}`,
          description,
          timeout: 0,
          actionProps: {
            children: 'Retry',
            onClick: () => {
              unsilenceProjectCloneToasts(id)
              void runCloneAction('Failed to retry clone', () =>
                retryProjectClone(project),
              )
            },
          },
          data: {
            hideCopyButton: cancelled,
            secondaryActionProps: {
              children: 'Remove project',
              onClick: () => void removeClonedProject(id),
            },
          },
        }),
      )
    }

    const showDone = (project: ChatProject) => {
      const { id, name } = project
      const notes = repositoryNotes(project.repository)
      const tracked = toasts.current.get(id)
      // Closed by hand while it ran, or shown above the composer.
      const seen =
        isProjectCloneToastSilenced(id) ||
        (tracked?.toastId === null && tracked.renderedKey !== '')
      unsilenceProjectCloneToasts(id)
      if (seen && notes.length === 0) {
        closeToast(id)
        return
      }
      const folder = tildePath(project.folders[0] ?? '')
      showToast(
        id,
        { renderedKey: 'done', phase: 'done', startedAt: 0 },
        stackedToast({
          type: notes.length > 0 ? 'warning' : 'success',
          title: `Cloned ${name}`,
          description: notes.length > 0 ? notes.join(' ') : folder,
          // Notes are read, not glanced at.
          timeout: notes.length > 0 ? 0 : 8_000,
          ...(seen
            ? {}
            : {
                actionProps: {
                  children: 'Open project',
                  onClick: () => {
                    closeToast(id)
                    openProject.current(project)
                  },
                },
              }),
          data: { hideCopyButton: true, fullDescription: true },
        }),
      )
    }

    const seen = new Set<string>()
    for (const project of projects) {
      seen.add(project.id)
      if (project.clone) showClone(project, project.clone)
      else if (
        toasts.current.has(project.id) &&
        toasts.current.get(project.id)?.phase !== 'done'
      )
        showDone(project)
    }
    for (const projectId of [...toasts.current.keys()])
      if (!seen.has(projectId)) closeToast(projectId)
  }, [projects, loaded, tick, rules, removeClonedProject])

  useEffect(() => {
    const tracked = toasts.current
    return () => {
      for (const { toastId } of tracked.values())
        if (toastId) toastManager.close(toastId)
      tracked.clear()
    }
  }, [])

  return null
}
