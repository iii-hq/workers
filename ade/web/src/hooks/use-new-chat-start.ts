/**
 * Seats an unsent chat nobody touched on the model new chats start on
 * (`harness::new-chat-model`: the project's own, else the global one). The
 * harness decides, so a chat that a schedule starts gets the same one.
 */
import { useEffect, useState } from 'react'
import type { ChatSettingsApi } from '@/hooks/use-chat-settings'
import type { ChatProject } from '@/lib/backend/projects'
import type { HarnessCatalog } from '@/lib/harnesses'
import {
  type NewChatStart,
  parseProjectNewChats,
  readNewChatStart,
} from '@/lib/new-chats'
import { hasStarted, markStarted } from '@/lib/unsent-chats'

export interface NewChatStartInput {
  /** The unsent chat; null when there is nothing to seat. */
  chat: {
    id: string
    projectId?: string
    root?: string
    /** Its agent profile, whose effort counts for more than the default's. */
    profile?: string
    /** It sits on the default already, which may be taken away. */
    seated?: boolean
    /** Somebody wrote in it: once it has its model, it keeps that, also when
     *  the default changes. */
    written?: boolean
  } | null
  /** `useChatSettings`: whether a default is set anywhere. */
  settings: Pick<
    ChatSettingsApi,
    'available' | 'loaded' | 'newChats' | 'newChatsStored'
  >
  /** `useChatProjects`: one may have a default of its own. */
  projects: {
    available: boolean
    loaded: boolean
    projects: ReadonlyArray<ChatProject>
  }
  /** An agent that is still starting can't take the chat yet. */
  catalog: HarnessCatalog
  /** Null: nothing is set, the rules without a default stand. */
  seat: (id: string, start: NewChatStart | null) => void
}

/** The last answer by question: the next new chat starts on it at once. */
const answers = new Map<string, NewChatStart | null>()

/** No send waits longer than this for an answer. */
const PATIENCE_MS = 3000

/** Whether the answer is still out, so that a send waits: the chat may move. */
export function useNewChatStart({
  chat,
  settings: { available, loaded, newChats, newChatsStored },
  projects,
  catalog,
  seat,
}: NewChatStartInput): boolean {
  const id = chat && !(chat.written && hasStarted(chat.id)) ? chat.id : null
  const projectId = chat?.projectId
  const root = chat?.root
  const profile = chat?.profile
  const own = projects.projects.map(({ new_chats }) =>
    parseProjectNewChats(new_chats),
  )
  // Without a default there is nothing to ask, and no chat waits.
  const asks =
    newChats !== null &&
    (newChats.default !== null ||
      own.some(({ mode }) => mode === 'set') ||
      chat?.seated === true)
  const question =
    id === null || !asks
      ? null
      : JSON.stringify([
          projectId,
          root,
          newChats,
          newChatsStored,
          own,
          catalog.harnesses.map((entry) => [entry.id, entry.state]),
        ])
  const [settled, setSettled] = useState<string | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: with another profile it is seated again
  useEffect(() => {
    if (id === null || question === null) return
    const settle = () => setSettled(`${id} ${question}`)
    const known = answers.get(question)
    if (known !== undefined) {
      seat(id, known)
      settle()
    }
    let open = true
    readNewChatStart({ projectId, root }).then(
      (start) => {
        answers.set(question, start)
        if (!open) return
        seat(id, start)
        settle()
      },
      () => {
        // The chat stays on what it has.
        if (open) settle()
      },
    )
    return () => {
      open = false
    }
  }, [id, question, profile, seat])

  const unread =
    available &&
    (!loaded || (newChats !== null && projects.available && !projects.loaded))
  const waiting =
    id !== null &&
    (unread || (question !== null && settled !== `${id} ${question}`))
  useEffect(() => {
    if (id !== null && available && !waiting) markStarted(id)
  }, [id, available, waiting])
  const [overdue, setOverdue] = useState<string | null>(null)
  useEffect(() => {
    if (!waiting) return
    const patience = setTimeout(() => setOverdue(id), PATIENCE_MS)
    return () => clearTimeout(patience)
  }, [waiting, id])
  return waiting && overdue !== id
}

export function resetNewChatStartForTests(): void {
  answers.clear()
}
