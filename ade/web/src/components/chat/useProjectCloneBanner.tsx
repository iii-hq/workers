/**
 * A chat whose project is still being cloned: the banner above the composer,
 * and why sending waits.
 *
 * Taken from T3 Code (apps/web/src/components/chat/useProjectCloneBanner.tsx
 * at 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the console's own status card, and the project can also be removed while
 * nobody knows how far its clone is.
 */
import { Download } from '@iii-workers/icons'
import { type ReactNode, useEffect } from 'react'
import { runCloneAction } from '@/components/projects/ProjectCloneToastCoordinator'
import { Button } from '@/components/shadcn/button'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useRemoveClonedProject } from '@/hooks/use-remove-cloned-project'
import {
  projectCloneError,
  projectClonePhase,
  projectCloneProgressSummary,
} from '@/lib/backend/project-clone-status'
import {
  retryProjectClone,
  stopProjectClone,
} from '@/lib/backend/project-clones'
import type { ChatProject } from '@/lib/backend/projects'
import {
  cloneQuietMs,
  useCloneClock,
  viewProjectClone,
} from '@/lib/project-clones'

export function useProjectCloneBanner(project: ChatProject | null): {
  projectCloneBanner: ReactNode
  projectCloneSendBlockReason: string | null
} {
  const removeClonedProject = useRemoveClonedProject()
  const clone = project?.clone
  const phase = clone ? projectClonePhase(clone) : null
  useCloneClock(phase === 'running')
  const viewedId = clone ? project?.id : undefined
  useEffect(
    () => (viewedId === undefined ? undefined : viewProjectClone(viewedId)),
    [viewedId],
  )
  if (!project || !clone || !phase)
    return { projectCloneBanner: null, projectCloneSendBlockReason: null }

  const { id, name } = project
  const removeProject = (
    <Button
      size="sm"
      variant="ghost"
      onClick={() => void removeClonedProject(id)}
    >
      Remove project
    </Button>
  )
  if (phase === 'running') {
    return {
      projectCloneSendBlockReason: 'Cloning repository',
      projectCloneBanner: (
        <StatusPanel
          className="mb-2"
          icon={<Download className="size-full" />}
          headline={`Cloning ${name}`}
          detail={projectCloneProgressSummary(clone, cloneQuietMs(clone))}
          action={
            <>
              {/* Nobody can stop it then, but the project can go. */}
              {clone.state === 'unknown' ? removeProject : null}
              <Button
                size="sm"
                variant="ghost"
                onClick={() =>
                  void runCloneAction('Failed to cancel clone', () =>
                    stopProjectClone(id),
                  )
                }
              >
                Cancel
              </Button>
            </>
          }
        />
      ),
    }
  }
  const cancelled = phase === 'cancelled'
  return {
    projectCloneSendBlockReason: 'Repository not cloned',
    projectCloneBanner: (
      <StatusPanel
        className="mb-2"
        role={cancelled ? 'status' : 'alert'}
        variant={cancelled ? 'warn' : 'alert'}
        icon={<Download className="size-full" />}
        headline={
          cancelled ? `Cancelled cloning ${name}` : `Failed to clone ${name}`
        }
        detail={
          cancelled
            ? 'Retry to bring in the repository.'
            : projectCloneError(clone)
        }
        action={
          <>
            {removeProject}
            <Button
              size="sm"
              variant="ghost"
              onClick={() =>
                void runCloneAction('Failed to retry clone', () =>
                  retryProjectClone(project),
                )
              }
            >
              Retry
            </Button>
          </>
        }
      />
    ),
  }
}
