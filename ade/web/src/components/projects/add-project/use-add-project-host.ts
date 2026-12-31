/**
 * The console around the "Add project" screen: what it reads, where it leads.
 *
 * Whether a late answer may still move the chat is T3 Code's
 * (`captureProjectOpen` in apps/web/src/components/CommandPalette.tsx at
 * 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a new chat is the blank one there is, so that one is watched too.
 */
import { useRef } from 'react'
import type { ScreenOption } from '@/components/workspace/use-screen-options'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { blankDraft } from '@/hooks/use-conversations'
import { upsertSavedFolder } from '@/lib/backend/folders'
import type { ChatProject } from '@/lib/backend/projects'
import { hideSideChats } from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { requestProjectChat } from '@/lib/chat-requests'
import { useConversationsCtx } from '@/lib/conversations-context'
import { unsentChat } from '@/lib/new-chat-draft'
import { projectOfChat } from '@/lib/project-clones'
import type { TabScreen } from '@/lib/workspace-tabs'
import type { Conversation } from '@/types/chat'
import type { AddProjectHost } from './use-add-project-views'

/** The newest project asked for, by the chat it is for; null while there is none. */
const latestProjectOpen = new Map<string | null, symbol>()

/** What the person picked for this chat. A folder it began with is no pick. */
function pickedPlace(chat: Conversation | undefined): string {
  if (!chat || chat.workingDirPrefilled) return ''
  return [chat.workingDir, chat.projectId, chat.noProject && 'none']
    .filter(Boolean)
    .join('\n')
}

export function useAddProjectHost({
  live,
  chatId,
  screenOptions,
  openScreen,
  openChat,
  openWorker,
  onClose,
  onExit,
}: {
  /** A real engine, not the gallery. */
  live: boolean
  chatId: string | undefined
  screenOptions: readonly ScreenOption[]
  openScreen: (screen: TabScreen) => void
  openChat: (id: string) => void
  /** The Workers page at this one, which can be added there. */
  openWorker: (name: string) => void
  onClose: () => void
  onExit: () => void
}): {
  host: AddProjectHost
  openExistingProject: (project: ChatProject) => void
} {
  const { conversations, active, shellAvailable, getDraftText } =
    useConversationsCtx()
  const capabilities = useChatCapabilities(live)
  const { projects } = useChatProjects(live)
  const { projectsFolder } = useChatSettings(live)
  const state = { conversations, projects, activeId: active?.id, getDraftText }
  const now = useRef(state)
  now.current = state

  // A chat can move away and back before its project is ready, so every render
  // looks, not only the last one.
  const waiting = useRef(new Map<string, { place: string; moved: boolean }>())
  for (const [id, chat] of waiting.current)
    if (pickedPlace(unsentChat(conversations, id)) !== chat.place)
      chat.moved = true

  const openFolderChat = (folder: string, forChat?: string) => {
    openScreen('chat')
    requestProjectChat({ folder, chatId: forChat })
  }
  const openLatestChat = (project: ChatProject, forChat?: string) => {
    const latest = forChat
      ? undefined
      : hideSideChats(now.current.conversations)
          .filter(
            (chat) =>
              !chat.draft &&
              !chat.parentId &&
              projectOfChat(chat, now.current.projects)?.id === project.id,
          )
          .sort((a, b) => b.updatedAt - a.updatedAt)[0]
    if (latest) openChat(latest.id)
    else openFolderChat(project.folders[0] ?? '', forChat)
  }

  return {
    openExistingProject: (project) => openLatestChat(project),
    host: {
      projects,
      capabilities,
      canBrowse: shellAvailable,
      projectsFolder: projectsFolder ?? null,
      currentProjectCwd: active
        ? (projectOfChat(active, projects)?.folders[0] ??
          active.workingDir ??
          null)
        : null,
      onClose,
      onExit,
      openProject: (_project, folder) => openFolderChat(folder, chatId),
      openExistingProject: (project) => openLatestChat(project, chatId),
      openFolder: async (folder) => {
        await upsertSavedFolder(folder)
        openFolderChat(folder, chatId)
      },
      openWorkerSetup: (worker) => {
        onClose()
        // Where accounts are connected, else the worker's own page, else its
        // row among the workers. One that doesn't run has only the last.
        const signsIn = capabilities.repositorySources.some(
          (source) => source.worker === worker,
        )
        const page =
          screenOptions.find(({ label }) => /^connections$/i.test(label)) ??
          screenOptions.find(({ source }) => source === worker)
        if (page && signsIn) openScreen(page.value)
        else openWorker(worker)
      },
      captureProjectOpen: () => {
        const { activeId } = now.current
        // Without a chat it is for, a new one starts, and that is the blank
        // one there is already. By the time of the answer it can be another.
        const chatToTake = () =>
          chatId ??
          blankDraft(
            now.current.conversations,
            now.current.activeId ?? null,
            (chat) =>
              Boolean(
                (
                  now.current.getDraftText?.(chat.id) ?? chat.draftText
                )?.trim() || chat.draftAttachments?.length,
              ),
          )?.id ??
          null
        const forChat = chatToTake()
        const request = Symbol()
        latestProjectOpen.set(forChat, request)
        const chat = {
          place: pickedPlace(
            forChat === null
              ? undefined
              : unsentChat(now.current.conversations, forChat),
          ),
          moved: false,
        }
        if (forChat !== null) waiting.current.set(forChat, chat)
        return () =>
          now.current.activeId === activeId &&
          latestProjectOpen.get(forChat) === request &&
          !chat.moved &&
          chatToTake() === forChat &&
          (forChat === null ||
            unsentChat(now.current.conversations, forChat) !== undefined)
      },
    },
  }
}
