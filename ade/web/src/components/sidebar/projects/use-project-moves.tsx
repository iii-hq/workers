import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import {
  type ChatProject,
  describeProjectError,
  NO_PROJECT,
} from '@/lib/backend/projects'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import { offerUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { MoveToProjectDialog } from './MoveToProjectDialog'

const NONE: readonly ChatProject[] = []
/** What a project's errors are told with, where none is being made. */
const NEW = { name: '', folders: [] }

/** The project a chat stands under; one that is gone counts as none. */
const projectOf = (
  chat: Pick<Conversation, 'projectId'> | undefined,
  projects: readonly ChatProject[],
) =>
  projects.some((p) => p.id === chat?.projectId)
    ? (chat?.projectId as string)
    : NO_PROJECT

export interface ProjectMoves {
  /** Move a chat, with an undo; `error` when that didn't work. */
  move: (
    id: string,
    to: string,
    how?: { keyboard?: boolean; partOf?: string },
  ) => Promise<{ error?: string }>
  of: (id: string) => string
}

/**
 * Moving chats between projects, by the menu's dialog or by drag, with a few
 * seconds to take it back. An undo goes back only from where the move put the
 * chat.
 */
export function useProjectMoves({
  chats,
  projects = NONE,
  onMove,
}: {
  /** Every chat this list knows, the archived ones too. */
  chats: readonly Conversation[]
  projects: readonly ChatProject[] | undefined
  /** Absent on an engine without projects. */
  onMove: ((id: string, projectId: string) => Promise<void>) | undefined
}): ProjectMoves & { ask: (id: string) => void; dialog: ReactNode } {
  const latest = useRef({ chats, projects, onMove })
  useEffect(() => {
    latest.current = { chats, projects, onMove }
  })
  const moves = useMemo<ProjectMoves>(() => {
    const chatOf = (id: string) =>
      latest.current.chats.find((chat) => chat.id === id)
    const of = (id: string) => projectOf(chatOf(id), latest.current.projects)
    const nameOf = (id: string) =>
      latest.current.projects.find((project) => project.id === id)?.name
    const write = async (id: string, to: string) => {
      try {
        await latest.current.onMove?.(id, to)
        return {}
      } catch (error) {
        return { error: describeProjectError(error, NEW).message }
      }
    }
    return {
      of,
      move: async (id, to, { keyboard, partOf } = {}) => {
        const from = of(id)
        if (from === to) return {}
        tellListFailure(null)
        const name = nameOf(to)
        const where = name ? `moved to “${name}”` : 'taken out of the project'
        const takeBack = offerUndo({
          kind: partOf ?? `move-to-project:${to}`,
          focus: keyboard,
          summary: (count) =>
            count === 1 || partOf ? `Chat ${where}` : `${count} chats ${where}`,
          undo: () => {
            const chat = chatOf(id)
            const now = of(id)
            // Gone, or back already.
            if (!chat || now === from) return
            if (now !== to) {
              const other = nameOf(now)
              tellStayed(
                chat.title,
                other
                  ? `it is in “${other}” by now`
                  : 'it is in no project by now',
              )
              return
            }
            void write(id, from).then(({ error }) => {
              if (error !== undefined)
                tellListFailure(`That could not be undone: ${error}`)
            })
          },
        })
        const result = await write(id, to)
        if (result.error !== undefined) takeBack()
        return result
      },
    }
  }, [])

  /* The last request stays for the dialog's way out. */
  const [asked, setAsked] = useState<{
    key: number
    open: boolean
    chat: string
  } | null>(null)
  return {
    ...moves,
    ask: (chat) =>
      setAsked((last) => ({ key: (last?.key ?? 0) + 1, open: true, chat })),
    dialog: asked ? (
      <MoveToProjectDialog
        key={asked.key}
        open={asked.open}
        onClose={() => setAsked({ ...asked, open: false })}
        projects={projects}
        from={projectOf(
          chats.find((chat) => chat.id === asked.chat),
          projects,
        )}
        onMove={(to, keyboard) => moves.move(asked.chat, to, { keyboard })}
      />
    ) : null,
  }
}
