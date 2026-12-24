import {
  type ClipboardEvent,
  type Ref,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import { ProjectChoices } from '@/components/projects/ProjectChoices'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useNewChatProject } from '@/hooks/use-new-chat-project'
import {
  cachedSavedFolders,
  listSavedFolders,
  type SavedFolder,
} from '@/lib/backend/folders'
import { NO_PROJECT, tildePath } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { loadArchivedGroups } from '@/lib/chat-list-arrangement'
import {
  attachToComposer,
  composerForSession,
  insertIntoComposer,
  requestComposerFocus,
} from '@/lib/composer-insert'
import {
  markedPlace,
  type NewChatPlace,
  newChatPlaces,
  placeGroups,
} from '@/lib/new-chat-places'
import { loadNewChatNoProject, saveNewChatNoProject } from '@/lib/storage'
import { isInvalidWorkspace, validateWorkspaceDir } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

const QUESTION = 'Which project is this chat for?'

/** What the quick dialog opens with once the project is picked. */
export interface NewChatStart {
  workingDir: string | null
  noProject: boolean
  text: string
  files: File[]
}

export interface AskProjectHandle {
  /**
   * Ask which project of this unsent chat, or of the one the quick dialog
   * is about to write (null). False when there is nothing to ask.
   */
  ask: (chatId: string | null) => boolean
}

interface Asked {
  chatId: string | null
  /** As they were when it opened: a row must not move under a key press. */
  folders: readonly SavedFolder[]
  archived: ReadonlySet<string>
  lastWasNone: boolean
}

interface Problem {
  chatId: string
  headline: string
  detail: string
}

interface AskProjectProps {
  ref: Ref<AskProjectHandle>
  conversations: readonly Conversation[]
  onWorkingDir: (chatId: string, dir: string) => void
  onNoProject: (chatId: string) => void
  onMoveToProject: (chatId: string, projectId: string) => Promise<void>
  onOpenDialog: (start: NewChatStart) => void
}

const NOTHING_ASKED: Asked = {
  chatId: null,
  folders: [],
  archived: new Set(),
  lastWasNone: false,
}

/**
 * A new chat asks which project it is for. The chat is there already, on the
 * last project, so its text, files and model are not touched by the answer.
 */
export function AskProject({
  ref,
  conversations,
  onWorkingDir,
  onNoProject,
  onMoveToProject,
  onOpenDialog,
}: AskProjectProps) {
  const setting = useNewChatProject()
  const caps = useChatCapabilities()
  const { available, loaded, error, projects } = useChatProjects()
  const phone = useMediaQuery('(max-width: 767px)')
  const [open, setOpen] = useState(false)
  const [asked, setAsked] = useState<Asked>(NOTHING_ASKED)
  const [query, setQuery] = useState('')
  const [pasted, setPasted] = useState<{ text: string; files: File[] }>({
    text: '',
    files: [],
  })
  const [picked, setPicked] = useState<{
    chatId: string
    place: NewChatPlace
  } | null>(null)
  const [problem, setProblem] = useState<Problem | null>(null)
  const conversationsRef = useRef(conversations)
  conversationsRef.current = conversations
  const unsent = (chatId: string) =>
    conversationsRef.current.find((c) => c.id === chatId && c.draft)

  // The folders are known before the first question, so it opens at once.
  useEffect(() => {
    if (caps.loaded) void listSavedFolders().catch(() => undefined)
  }, [caps.loaded])

  const places = useMemo(
    () =>
      newChatPlaces(projects, asked.folders, (key) => asked.archived.has(key)),
    [projects, asked],
  )
  const marked = markedPlace(places, asked.lastWasNone)
  const { groups, matched } = useMemo(
    () => placeGroups(places, marked, query),
    [places, marked, query],
  )

  const ask = (chatId: string | null): boolean => {
    if (open) return true
    if (setting.value !== 'ask' || !caps.loaded || (available && !loaded))
      return false
    const next: Asked = {
      chatId,
      folders: cachedSavedFolders(),
      archived: loadArchivedGroups(),
      lastWasNone: loadNewChatNoProject(),
    }
    // Folders stand in for projects on a harness that has none of its own.
    const several = newChatPlaces(projects, next.folders, (key) =>
      next.archived.has(key),
    ).filter((place) => place.kind === (available ? 'project' : 'folder'))
    if (several.length < 2) return false
    setAsked(next)
    setQuery('')
    setPasted({ text: '', files: [] })
    setProblem(null)
    setOpen(true)
    return true
  }
  useImperativeHandle(ref, () => ({ ask }))

  const answer = (place: NewChatPlace) => {
    if (!open) return
    const { chatId } = asked
    // Closed first: while the list is open it holds the focus, and a phone
    // shows its keyboard only for a focus inside the tap.
    flushSync(() => setOpen(false))
    saveNewChatNoProject(place.kind === 'none')
    const folder = place.folders[0]
    if (chatId === null) {
      onOpenDialog({
        workingDir: folder ?? null,
        noProject: place.kind === 'none',
        ...pasted,
      })
      return
    }
    const chat = unsent(chatId)
    if (!chat) return
    const projectId = place.projectId ?? NO_PROJECT
    if (chat.projectId && chat.projectId !== projectId)
      void onMoveToProject(chatId, projectId)
    if (folder === undefined) onNoProject(chatId)
    else {
      if (chat.workingDir !== folder) onWorkingDir(chatId, folder)
      void checkFolder(chatId, place)
    }
    setPicked({ chatId, place })
    const composerId = composerForSession(chatId) ?? undefined
    if (pasted.text) insertIntoComposer(pasted.text, { composerId })
    attachToComposer(pasted.files, composerId)
    requestComposerFocus(composerId)
  }

  // After the answer, so picking never waits for the disk.
  const checkFolder = async (chatId: string, place: NewChatPlace) => {
    for (const dir of place.folders) {
      const result = await validateWorkspaceDir(dir)
      // Sent, or put somewhere else in the meantime.
      if (unsent(chatId)?.workingDir !== place.folders[0]) return
      if (result.ok) {
        if (result.path !== place.folders[0]) onWorkingDir(chatId, result.path)
        return
      }
      if (!isInvalidWorkspace(result)) return
    }
    setProblem({
      chatId,
      headline: `The folder of “${place.name}” is gone.`,
      detail: `${tildePath(place.folders[0])} can't be opened. What you wrote is still here.`,
    })
  }

  // Deleted in another window after it was picked here.
  const pickedProject = picked?.place.projectId
  const deleted =
    available &&
    loaded &&
    !error &&
    pickedProject !== undefined &&
    !projects.some((project) => project.id === pickedProject)
  useEffect(() => {
    if (!deleted || !picked) return
    setPicked(null)
    setProblem({
      chatId: picked.chatId,
      headline: `The project “${picked.place.name}” was deleted.`,
      detail: `This chat keeps the folder ${tildePath(picked.place.folders[0])} and what you wrote.`,
    })
  }, [deleted, picked])

  const onPaste = (event: ClipboardEvent) => {
    const text = event.clipboardData.getData('text/plain')
    const files = Array.from(event.clipboardData.files)
    if (!text && files.length === 0) return
    event.preventDefault()
    setPasted((before) => ({
      text: [before.text, text].filter(Boolean).join('\n'),
      files: [...before.files, ...files],
    }))
  }

  const dismiss = (next: boolean) => {
    if (!next) answer(marked)
  }
  const afterClose = (next: boolean) => {
    if (!next && asked.chatId !== null)
      requestComposerFocus(composerForSession(asked.chatId) ?? undefined)
  }
  const choices = (
    <ProjectChoices
      groups={groups}
      matched={matched}
      query={query}
      onQueryChange={setQuery}
      onChoose={answer}
      onPaste={onPaste}
      status={
        pasted.text || pasted.files.length > 0
          ? 'What you pasted goes into your message.'
          : null
      }
      escapeLabel={`Take ${marked.name}`}
      phone={phone}
    />
  )
  const shown =
    problem && unsent(problem.chatId) && !open ? (
      <StatusPanel
        role="alert"
        variant="warn"
        headline={problem.headline}
        detail={problem.detail}
        action={
          <>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                if (!ask(problem.chatId)) setProblem(null)
              }}
            >
              Choose a project
            </Button>
            <Button variant="quiet" size="sm" onClick={() => setProblem(null)}>
              Dismiss
            </Button>
          </>
        }
      />
    ) : null

  return (
    <>
      {phone ? (
        <BottomSheet
          open={open}
          onOpenChange={dismiss}
          onOpenChangeComplete={afterClose}
        >
          <BottomSheetContent
            heading={QUESTION}
            closeLabel={`Take ${marked.name}`}
            className="h-[min(36rem,calc(100dvh-1.5rem))]"
          >
            {choices}
          </BottomSheetContent>
        </BottomSheet>
      ) : (
        <Dialog
          open={open}
          onOpenChange={dismiss}
          onOpenChangeComplete={afterClose}
        >
          <DialogContent
            variant="palette"
            showCloseButton={false}
            finalFocus={false}
          >
            <DialogTitle className="sr-only">{QUESTION}</DialogTitle>
            {choices}
          </DialogContent>
        </Dialog>
      )}
      {shown}
    </>
  )
}
