import {
  type ReactNode,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { refreshChatProjects } from '@/hooks/use-chat-projects'
import { createProject, listProjects } from '@/lib/backend/projects'
import { getSession, listSessionsInFolder } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import {
  type FolderChat,
  type TurnEngine,
  turnIntoProject,
} from '@/lib/turn-into-project'
import { fetchSharedFolders } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

function folderChat({ session_id, metadata = {} }: SessionMeta): FolderChat {
  const text = (value: unknown) =>
    typeof value === 'string' && value ? value : undefined
  const scope = metadata.fs_scope as { root?: unknown } | null | undefined
  return {
    id: session_id,
    workingDir: text(scope?.root),
    projectId: text(metadata.project_id),
    parentId: text(metadata.parent_session_id) ?? text(metadata.side_chat_of),
  }
}

const ENGINE: Omit<TurnEngine, 'move'> = {
  projects: async () => (await listProjects()).projects,
  sharedFolders: fetchSharedFolders,
  chat: async (id) => {
    const session = await getSession(id)
    return session && folderChat(session)
  },
  chatsIn: async (folder) =>
    (await listSessionsInFolder(folder)).map(folderChat),
  create: createProject,
}

interface Failure {
  id: string
  error: string
  /** A closed one stays, so its words don't go before its dialog does. */
  open: boolean
}

/**
 * "Turn into project" for a chat list: the action, and the dialog that says
 * why it failed and tries again. Both live beside the list, not in a row: the
 * row leaves its place as soon as its chat is in the project.
 */
export function useTurnIntoProject(
  conversations: readonly Conversation[],
  move: TurnEngine['move'],
  engine: Omit<TurnEngine, 'move'> = ENGINE,
): { turnIntoProject: (id: string) => void; turnIntoProjectDialog: ReactNode } {
  // Several can fail; one is on the screen at a time.
  const [failures, setFailures] = useState<readonly Failure[]>([])
  const running = useRef(new Set<string>())
  // A second try works with the chats as they are by then.
  const latest = useRef({ conversations, move, engine })
  useLayoutEffect(() => {
    latest.current = { conversations, move, engine }
  })

  const run = useCallback(async (id: string) => {
    const { conversations, move, engine } = latest.current
    if (running.current.has(id)) return
    running.current.add(id)
    try {
      const title = conversations.find((c) => c.id === id)?.title ?? ''
      await turnIntoProject({ id, title }, conversations, { ...engine, move })
    } finally {
      running.current.delete(id)
      void refreshChatProjects()
    }
  }, [])

  const turn = useCallback(
    (id: string) => {
      run(id).catch(({ message }: Error) =>
        setFailures((all) => [
          ...all.filter((failure) => failure.id !== id),
          { id, error: message, open: true },
        ]),
      )
    },
    [run],
  )

  const shown = failures.find((failure) => failure.open)
  return {
    turnIntoProject: turn,
    turnIntoProjectDialog: failures.map((failure) => (
      <ConfirmDialog
        key={failure.id}
        open={failure === shown}
        onOpenChange={(open) => {
          if (open) return
          setFailures((all) =>
            all.map((each) =>
              each.id === failure.id ? { ...each, open: false } : each,
            ),
          )
        }}
        title="Couldn't turn this chat into a project"
        description="Try again to go on where it stopped. If the project is there already, “Move to project” brings a chat into it as well."
        confirmLabel="Turn into project"
        busyLabel="Turning into project…"
        error={failure.error}
        onConfirm={() => run(failure.id)}
      />
    )),
  }
}
