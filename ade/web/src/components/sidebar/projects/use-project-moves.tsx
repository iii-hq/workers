import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import {
  type ChatProject,
  describeProjectError,
  NO_PROJECT,
  projectOf as projectForPath,
} from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import type { HarnessCatalog } from '@/lib/harnesses'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import {
  canChangeProjectFolder,
  checkedFolder,
  FOLDER_WAITS,
} from '@/lib/project-folder'
import { offerUndo } from '@/lib/undo-offers'
import { requestFolderOnOpen } from '@/lib/working-directory-request'
import type { Conversation } from '@/types/chat'
import { MoveToProjectDialog } from './MoveToProjectDialog'

const NONE: readonly ChatProject[] = []
/** The last move or undo of each chat. On a phone the list is gone while the
 *  chat is open, so an older one can't see a newer one in its own chats. */
const last = new Map<string, symbol>()
const begin = (id: string) => {
  const mine = Symbol()
  last.set(id, mine)
  return () => last.get(id) === mine
}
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
  /** Move a chat, with an undo; `error` when that didn't work, `undone` when
   *  it was taken back before the engine answered. */
  move: (
    id: string,
    to: string,
    /** The kind of the undo that takes something else back too. */
    partOf?: string,
    withFolder?: boolean,
  ) => Promise<{ error?: string; undone?: boolean }>
  of: (id: string) => string
  /** What the undo says of one chat moved there. */
  said: (to: string) => string
}

/**
 * Moving chats between projects, by the menu's dialog or by drag, with a few
 * seconds to take it back. An undo goes back only from where the move put the
 * chat.
 */
export function useProjectMoves({
  chats,
  projects = NONE,
  archived,
  harnesses,
  openChat,
  onMove,
}: {
  /** Every chat this list knows, the archived ones too. */
  chats: readonly Conversation[]
  projects: readonly ChatProject[] | undefined
  /** Whether a project is out of the way: a chat would be gone from sight. */
  archived: (projectId: string) => boolean
  /** Which harnesses follow a chat into another folder. */
  harnesses: HarnessCatalog
  /** Only when the composer can pick a working directory. */
  openChat?: (id: string) => void
  /** Absent on an engine without projects. */
  onMove: ((id: string, projectId: string) => Promise<void>) | undefined
}): ProjectMoves & { ask: (id: string) => void; dialog: ReactNode } {
  const latest = useRef({ chats, projects, onMove, openChat })
  useEffect(() => {
    latest.current = { chats, projects, onMove, openChat }
  })
  const moves = useMemo<ProjectMoves>(() => {
    const chatOf = (id: string) =>
      latest.current.chats.find((chat) => chat.id === id)
    const of = (id: string) => projectOf(chatOf(id), latest.current.projects)
    const nameOf = (id: string) =>
      latest.current.projects.find((project) => project.id === id)?.name
    const write = async (
      id: string,
      to: string,
    ): Promise<{ error?: string }> => {
      try {
        await latest.current.onMove?.(id, to)
        return {}
      } catch (error) {
        return { error: describeProjectError(error, NEW).message }
      }
    }
    const where = (to: string) => {
      const name = nameOf(to)
      return name ? `moved to “${name}”` : 'taken out of the project'
    }
    return {
      of,
      said: (to) => `Chat ${where(to)}`,
      move: async (id, to, partOf, withFolder) => {
        const from = of(id)
        if (from === to) return {}
        const isLast = begin(id)
        const before = chatOf(id)?.workingDir
        const project = latest.current.projects.find((p) => p.id === to)
        let path: string | undefined
        if (
          withFolder &&
          before &&
          project?.folders[0] &&
          !projectForPath(before, [project])
        ) {
          try {
            path = await checkedFolder(project.folders[0], chatOf(id), before)
          } catch (error) {
            return { error: errText(error) }
          }
          // A turn may have started while the folder was checked.
          if (chatOf(id)?.status === 'working') return { error: FOLDER_WAITS }
          if (
            !isLast() ||
            of(id) !== from ||
            chatOf(id)?.workingDir !== before ||
            latest.current.projects.find((p) => p.id === to)?.folders[0] !==
              project.folders[0]
          )
            return { error: 'The chat changed. Choose the project again.' }
        }
        let changed = false
        let cancel: (() => void) | undefined
        const open = (from: string, path: string) => {
          latest.current.openChat?.(id)
          cancel = requestFolderOnOpen({ sessionId: id, from, path }, (ok) => {
            changed = ok
            if (!ok)
              tellListFailure("The chat moved but its folder didn't change.")
          })
        }
        tellListFailure(null)
        const done = where(to)
        let undone = false
        const takeBack = offerUndo({
          kind: partOf ?? `move-to-project:${to}`,
          summary: (count) =>
            count === 1 || partOf ? `Chat ${done}` : `${count} chats ${done}`,
          undo: () => {
            undone = true
            cancel?.()
            const isLastBack = begin(id)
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
            void write(id, from).then(async ({ error }) => {
              if (error !== undefined)
                return tellListFailure(`That could not be undone: ${error}`)
              if (!changed || !path || !before) return
              // A list that is gone still has the folder from before.
              const known = chatOf(id)?.workingDir
              if (known !== path && known !== before) return
              try {
                const old = await checkedFolder(before, chatOf(id), path)
                // The chat's own view knows whether it still works in `path`.
                if (isLastBack()) open(path, old)
              } catch (err) {
                tellListFailure(
                  `Project restored. Folder unchanged: ${errText(err)}`,
                )
              }
            })
          },
        })
        const result = await write(id, to)
        if (result.error !== undefined) takeBack()
        else if (!undone && isLast()) {
          if (before && path) open(before, path)
          else if (withFolder) latest.current.openChat?.(id)
        }
        return { ...result, undone }
      },
    }
  }, [])

  /* The last request stays for the dialog's way out. */
  const [asked, setAsked] = useState<{
    key: number
    open: boolean
    chat: string
  } | null>(null)
  const target = asked
    ? chats.find((chat) => chat.id === asked.chat)
    : undefined
  return {
    ...moves,
    ask: (chat) =>
      setAsked((last) => ({ key: (last?.key ?? 0) + 1, open: true, chat })),
    dialog: asked ? (
      <MoveToProjectDialog
        key={asked.key}
        open={asked.open}
        onClose={() => setAsked({ ...asked, open: false })}
        projects={projects.filter((project) => !archived(project.id))}
        from={projectOf(target, projects)}
        canChangeFolder={
          !!openChat && canChangeProjectFolder(target, harnesses)
        }
        onMove={(to, withFolder) =>
          moves.move(asked.chat, to, undefined, withFolder)
        }
      />
    ) : null,
  }
}
