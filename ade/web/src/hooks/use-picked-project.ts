import { useEffect, useRef, useState } from 'react'
import {
  type ChatProject,
  NO_PROJECT,
  projectOf,
  tildePath,
} from '@/lib/backend/projects'
import { unsentChat } from '@/lib/new-chat-draft'
import type { NewChatPlace } from '@/lib/new-chat-places'
import { isInvalidWorkspace, validateWorkspaceDir } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

/** Something about the picked place that the person has to know. */
export interface PickedProblem {
  chatId: string
  /** The folder it is about. */
  dir: string
  headline: string
  detail: string
}

interface Picked {
  chatId: string
  place: NewChatPlace
  /** The folder it gave the chat. Another one there was picked by hand. */
  dir: string
  /** The project was named too, because the folder does not say it. */
  named: boolean
}

/**
 * What becomes of a pick: whether its folder is there, and whether its
 * project still is, for as long as the chat is unsent and stays there.
 */
export function usePickedProject({
  chats,
  projects,
  projectsKnown,
  onWorkingDir,
  onMoveToProject,
}: {
  chats: readonly Conversation[]
  projects: readonly ChatProject[]
  projectsKnown: boolean
  onWorkingDir: (chatId: string, dir: string) => void
  onMoveToProject: (chatId: string, projectId: string) => void
}): {
  problem: PickedProblem | null
  clearProblem: () => void
  pick: (chatId: string, place: NewChatPlace) => void
} {
  const [picked, setPicked] = useState<Picked | null>(null)
  const [problem, setProblem] = useState<PickedProblem | null>(null)
  const now = useRef({ chats, projects })
  now.current = { chats, projects }
  const gone = useRef(false)
  useEffect(() => {
    gone.current = false
    return () => {
      gone.current = true
    }
  }, [])

  // Whether its folder had been made, as last seen: a deleted project can't say.
  const cloning = useRef(false)
  const project = projects.find(({ id }) => id === picked?.place.projectId)
  if (project) cloning.current = project.clone !== undefined

  const chat = picked ? unsentChat(chats, picked.chatId) : undefined
  const left = picked !== null && chat?.workingDir !== picked.dir
  const projectId = picked?.place.projectId
  const deleted =
    projectsKnown &&
    projectId !== undefined &&
    !projects.some((project) => project.id === projectId)

  useEffect(() => {
    if (!picked || (!left && !deleted)) return
    setPicked(null)
    // A worktree picked by hand lies outside its project all the same.
    if (
      chat &&
      picked.named &&
      !chat.keepFolder &&
      chat.projectId === projectId
    ) {
      const project = projectOf(chat.workingDir, projects)
      onMoveToProject(picked.chatId, project?.id ?? NO_PROJECT)
    }
    if (left) return
    setProblem({
      chatId: picked.chatId,
      dir: picked.dir,
      headline: `The project “${picked.place.name}” was deleted.`,
      detail: cloning.current
        ? 'What you wrote is still here. Its folder may not be there, so choose another project or folder.'
        : `This chat keeps the folder ${tildePath(picked.dir)} and what you wrote.`,
    })
  }, [picked, left, deleted, chat, projectId, projects, onMoveToProject])

  // Sent, or in another folder now: it is no longer true.
  const over =
    problem !== null &&
    unsentChat(chats, problem.chatId)?.workingDir !== problem.dir
  useEffect(() => {
    if (over) setProblem(null)
  }, [over])

  // After the answer, so picking never waits for the disk.
  const check = async (chatId: string, place: NewChatPlace) => {
    const [first] = place.folders
    // Still being cloned: the folder comes with the last step.
    if (now.current.projects.some((p) => p.id === place.projectId && p.clone))
      return
    for (const dir of place.folders) {
      const result = await validateWorkspaceDir(dir)
      // This pane is closed, so it no longer knows where the chat is.
      if (gone.current) return
      // Sent, or put somewhere else in the meantime.
      if (unsentChat(now.current.chats, chatId)?.workingDir !== first) return
      if (result.ok) {
        if (result.path === first) return
        // Behind a link the folder lies outside the project's own.
        const named =
          place.projectId !== undefined &&
          projectOf(result.path, now.current.projects)?.id !== place.projectId
        onWorkingDir(chatId, result.path)
        if (named) onMoveToProject(chatId, place.projectId as string)
        setPicked({ chatId, place, dir: result.path, named })
        if (dir !== first)
          setProblem({
            chatId,
            dir: result.path,
            headline: `The folder ${tildePath(first)} is gone.`,
            detail: `This chat now works in ${tildePath(result.path)}, the next folder of “${place.name}”.`,
          })
        return
      }
      if (!isInvalidWorkspace(result)) return
    }
    setProblem({
      chatId,
      dir: first,
      headline: `The folder of “${place.name}” is gone.`,
      detail: `${tildePath(first)} can't be opened. What you wrote is still here.`,
    })
  }

  const pick = (chatId: string, place: NewChatPlace) => {
    const [dir] = place.folders
    setProblem(null)
    if (dir === undefined) {
      setPicked(null)
      return
    }
    setPicked({ chatId, place, dir, named: false })
    void check(chatId, place)
  }
  return { problem, clearProblem: () => setProblem(null), pick }
}
