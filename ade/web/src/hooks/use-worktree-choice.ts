import { useMemo } from 'react'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { projectOf } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { worktreeStart } from '@/lib/chat-worktree'
import type { Conversation } from '@/types/chat'

/** Whether one new chat works in a git worktree of its own. */
export interface WorktreeChoice {
  /** The person's pick, or without one what the settings say. */
  on: boolean
  set: (on: boolean) => void
  /** It starts from the remote's newest commit, not from what is here. */
  fromRemote: boolean
}

type Asked = Pick<
  Conversation,
  | 'id'
  | 'draft'
  | 'parentId'
  | 'projectId'
  | 'workingDir'
  | 'keepFolder'
  | 'noProject'
  | 'pickedWorktree'
>

/**
 * The choice for an unsent chat; undefined where there is none: the harness
 * has no such setting, the IDE worker makes no worktrees, or the chat has
 * started, has no folder yet, or keeps the one it was given. The rule is
 * `startNewChat`'s. Only a folder in no git repository gets none all the same;
 * a chat somebody picked one for says so.
 */
export function useWorktreeChoice(
  chat: Asked,
  pick: ((id: string, on: boolean) => void) | undefined,
  enabled = true,
): WorktreeChoice | undefined {
  const { createWorktrees } = useChatCapabilities(enabled)
  const { worktrees } = useChatSettings(enabled)
  const { projects } = useChatProjects(enabled)
  const { id, draft, parentId, projectId, workingDir, keepFolder, noProject } =
    chat
  const can =
    enabled &&
    createWorktrees &&
    draft === true &&
    !parentId &&
    !keepFolder &&
    !noProject &&
    Boolean(workingDir)
  const project = projectId
    ? projects.find((one) => one.id === projectId)
    : projectOf(workingDir ?? null, projects)
  const on = worktreeStart(worktrees, project, chat.pickedWorktree) !== null
  const fromRemote = worktrees?.fromRemote
  return useMemo(
    () =>
      can && pick && fromRemote !== undefined
        ? { on, fromRemote, set: (next) => pick(id, next) }
        : undefined,
    [can, pick, fromRemote, on, id],
  )
}
