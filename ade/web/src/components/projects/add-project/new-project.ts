/**
 * A new project from its name (`useNewProject`).
 *
 * Taken from T3 Code (apps/web/src/hooks/useNewProject.ts at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: without publishing it to a host, and with the folder it goes into.
 */
import { stackedToast, toastManager } from '@/components/ui/Toast'
import { applyProject, refreshChatProjects } from '@/hooks/use-chat-projects'
import {
  attemptKey,
  createNewProject,
  projectErrorMessage,
  settleAttempt,
} from '@/lib/backend/project-clones'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import { failureTeller } from './failure-message'

/** Whether it was made. */
export async function createNamedProject(
  input: { readonly name: string; readonly folder: string },
  openProject: (project: ChatProject) => void,
): Promise<boolean> {
  const attempt = { kind: 'new', ...input }
  const tell = failureTeller()
  let created: Awaited<ReturnType<typeof createNewProject>>
  try {
    created = await createNewProject({ ...input, key: attemptKey(attempt) })
  } catch (error) {
    settleAttempt(attempt, error)
    tell('Could not create the project', projectErrorMessage(error))
    return false
  }
  settleAttempt(attempt)
  const { project, commitError } = created
  const folder = tildePath(project.folders[0] ?? '')
  toastManager.add(
    stackedToast(
      commitError === undefined
        ? {
            type: 'success',
            title: `Created ${project.name}`,
            description: folder,
          }
        : {
            type: 'warning',
            title: `Created ${project.name} without a first commit`,
            description: `${commitError} The project is in ${folder}.`,
            timeout: 0,
            data: { fullDescription: true },
          },
    ),
  )
  applyProject(project)
  void refreshChatProjects()
  openProject(project)
  return true
}
