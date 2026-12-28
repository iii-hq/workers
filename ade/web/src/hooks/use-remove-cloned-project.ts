/**
 * "Remove project" on a clone that failed, was stopped or is not heard of.
 *
 * Taken from T3 Code (apps/web/src/hooks/useRemoveClonedProject.ts at
 * 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the project's chats stay, with what was written in them.
 */
import { useCallback } from 'react'
import { stackedToast, toastManager } from '@/components/ui/Toast'
import { refreshChatProjects } from '@/hooks/use-chat-projects'
import { projectErrorMessage } from '@/lib/backend/project-clones'
import { deleteProject } from '@/lib/backend/projects'

export function useRemoveClonedProject() {
  return useCallback(async (projectId: string): Promise<boolean> => {
    try {
      await deleteProject(projectId)
    } catch (error) {
      toastManager.add(
        stackedToast({
          type: 'error',
          title: 'Failed to remove project',
          description: projectErrorMessage(error),
        }),
      )
      return false
    }
    void refreshChatProjects()
    return true
  }, [])
}
