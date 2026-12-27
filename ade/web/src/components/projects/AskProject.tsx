import {
  type ClipboardEvent,
  type Ref,
  type RefObject,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import { AskProjectSurface } from '@/components/projects/AskProjectSurface'
import { listProjectSources } from '@/components/projects/add-project/sources'
import { PickedProjectNotice } from '@/components/projects/PickedProjectNotice'
import { ProjectChoices } from '@/components/projects/ProjectChoices'
import { useAskRequest, useSavedFoldersRead } from '@/hooks/use-ask-request'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useNewChatProject } from '@/hooks/use-new-chat-project'
import { usePickedProject } from '@/hooks/use-picked-project'
import { cachedSavedFolders, type SavedFolder } from '@/lib/backend/folders'
import { NO_PROJECT } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { loadArchivedGroups } from '@/lib/chat-list-arrangement'
import { composerForSession, requestComposerFocus } from '@/lib/composer-insert'
import {
  addToDraft,
  type DraftStore,
  hasPasted,
  NOTHING_PASTED,
  type Pasted,
  pastedFrom,
  unsentChat,
  watchCaret,
  withPasted,
} from '@/lib/new-chat-draft'
import {
  currentPlace,
  markedPlace,
  type NewChatPlace,
  newChatPlaces,
  placeGroups,
  placeWasChosen,
} from '@/lib/new-chat-places'
import {
  closeNewChatPage,
  type NewChatQuestion,
} from '@/lib/palette/new-chat-page'
import { requestPaletteOpen } from '@/lib/palette/open-request'
import { searchChoiceGroups } from '@/lib/project-choice-search'
import { loadNewChatNoProject, saveNewChatNoProject } from '@/lib/storage'
import type { Conversation } from '@/types/chat'

/** What a chat starts with once its project is picked. */
export interface NewChatStart extends Pasted {
  /** Absent: nobody picked one, the usual default. */
  workingDir?: string | null
  noProject: boolean
}

export interface AskProjectHandle {
  /** Ask for this unsent chat, as soon as it is known whether to. */
  ask: (chatId: string) => void
  /**
   * Ask for the chat the quick dialog is about to write. False when there is
   * nothing to ask, or it is not known yet: the dialog has its own picker.
   */
  askForDialog: () => boolean
  /** A chat was put in this folder without a question: it belongs to that
      folder's project from now on, and says so when the folder is gone.
      `orNext`: it takes the project's next folder first. */
  check: (chatId: string, dir: string, orNext?: boolean) => void
}

interface Asked {
  chatId: string | null
  /** As they were when it opened: a row must not move under a key press. */
  chat: Conversation | undefined
  folders: readonly SavedFolder[]
  foldersRead: boolean
  archived: ReadonlySet<string>
  lastWasNone: boolean
}

interface AskProjectProps {
  ref: Ref<AskProjectHandle>
  conversations: readonly Conversation[]
  /** The chat this pane shows. */
  shownId: string | null | undefined
  /** The pane's own element: whether it is on screen. */
  pane: RefObject<HTMLElement | null>
  /** The IDE worker is there. Until then nobody knows where a chat can go. */
  ready: boolean
  drafts: DraftStore
  onWorkingDir: (chatId: string, dir: string) => void
  onNoProject: (chatId: string) => void
  onMoveToProject: (chatId: string, projectId: string) => Promise<void>
  onOpenDialog: (start: NewChatStart) => void
  /** The chat is gone, but something was pasted for it: start another one. */
  onStartAnother: (start: NewChatStart) => void
}

const NOTHING_ASKED: Asked = {
  chatId: null,
  chat: undefined,
  folders: [],
  foldersRead: false,
  archived: new Set(),
  lastWasNone: false,
}

/**
 * A new chat asks which project it is for, on a page of the command palette.
 * The chat is there already, so its text, files and model are not touched by
 * the answer.
 */
export function AskProject({
  ref,
  conversations,
  shownId,
  pane,
  ready,
  drafts,
  onWorkingDir,
  onNoProject,
  onMoveToProject,
  onOpenDialog,
  onStartAnother,
}: AskProjectProps) {
  const setting = useNewChatProject()
  const caps = useChatCapabilities()
  const { available, loaded, error, projects } = useChatProjects()
  // As wide as the palette when it fills the screen.
  const phone = useMediaQuery('(max-width: 639px)')
  const saved = useSavedFoldersRead(caps)
  const [open, setOpen] = useState(false)
  const [asked, setAsked] = useState<Asked>(NOTHING_ASKED)
  const [query, setQuery] = useState('')
  const [pasted, setPasted] = useState<Pasted>(NOTHING_PASTED)
  const caretIsFree = useRef<(() => boolean) | null>(null)
  const move = (chatId: string, projectId: string) =>
    void onMoveToProject(chatId, projectId).catch(() => undefined)
  /** A project the chat was put in by name does not go with it. */
  const leaveProject = (chat: Conversation | undefined, to: NewChatPlace) => {
    const projectId = to.projectId ?? NO_PROJECT
    if (chat?.projectId !== undefined && chat.projectId !== projectId)
      move(chat.id, projectId)
  }

  // The folders are read once the capabilities are known, so this waits for both.
  const settled =
    ready &&
    (!available || loaded) &&
    setting.settled &&
    saved.state !== 'pending'

  const { places, marked } = useMemo(() => {
    const { chat, folders } = asked
    const all = newChatPlaces(projects, folders, (key) =>
      asked.archived.has(key),
    )
    const current = chat ? currentPlace(chat, projects, folders) : null
    const top = markedPlace(all, {
      current,
      chosen: chat !== undefined && placeWasChosen(chat),
      lastWasNone: asked.lastWasNone,
      foldersRead: asked.foldersRead,
    })
    return {
      // Found by a search, it is still the place the chat is in.
      places: all.map((place) =>
        top?.own && place.id === top.place.id ? top.place : place,
      ),
      marked: top,
    }
  }, [projects, asked])
  const { groups, matched } = useMemo(
    () => placeGroups(places, marked, query),
    [places, marked, query],
  )

  // "git" or "clone" typed here finds the way to add what isn't there yet.
  const sources = useMemo(
    () =>
      query.trim() === ''
        ? []
        : searchChoiceGroups(
            [
              {
                value: 'sources',
                items: listProjectSources({ capabilities: caps }).map(
                  (source) => ({
                    ...source,
                    searchTerms: [source.title, ...source.searchTerms],
                  }),
                ),
              },
            ],
            query,
          ).flatMap((group) => group.items),
    [caps, query],
  )

  const show = (chatId: string | null, always = false): boolean => {
    const next: Asked = {
      chatId,
      chat: chatId === null ? undefined : unsentChat(conversations, chatId),
      folders: cachedSavedFolders(),
      foldersRead: saved.state === 'read',
      archived: loadArchivedGroups(),
      lastWasNone: loadNewChatNoProject(),
    }
    // Folders stand in for projects on a harness that has none of its own.
    const several = newChatPlaces(projects, next.folders, (key) =>
      next.archived.has(key),
    ).filter((place) => place.kind === (available ? 'project' : 'folder'))
    if (!always && (setting.value !== 'ask' || several.length < 2)) return false
    setAsked(next)
    setQuery('')
    setPasted(NOTHING_PASTED)
    setOpen(true)
    return true
  }
  const picked = usePickedProject({
    chats: conversations,
    projects,
    projectsKnown: available && loaded && !error,
    onWorkingDir,
    onMoveToProject: move,
  })
  const request = useAskRequest({
    settled,
    chats: conversations,
    shownId,
    pane,
    drafts,
    onAsk: show,
  })
  useImperativeHandle(ref, () => ({
    ask: (chatId) => {
      if (open) return
      saved.retry()
      request(chatId)
    },
    askForDialog: () => {
      if (open) return true
      saved.retry()
      return settled && show(null)
    },
    check: (chatId, dir, orNext = false) => {
      const to = currentPlace({ workingDir: dir }, projects, [])
      if (!to) return
      leaveProject(unsentChat(conversations, chatId), to)
      picked.pick(chatId, orNext ? to : { ...to, folders: [dir] })
    },
  }))

  /** Put the chat there. Its own place is where it is already. */
  const place = (chat: Conversation, to: NewChatPlace) => {
    const projectId = to.projectId ?? NO_PROJECT
    if (to.id === marked?.place.id && marked.own) {
      // Only a project deleted meanwhile is taken off the chat.
      if (
        chat.projectId !== undefined &&
        chat.projectId !== projectId &&
        !projects.some((project) => project.id === chat.projectId)
      )
        move(chat.id, projectId)
      return
    }
    saveNewChatNoProject(to.kind === 'none')
    leaveProject(chat, to)
    const [dir] = to.folders
    if (dir === undefined) onNoProject(chat.id)
    else onWorkingDir(chat.id, dir)
    picked.pick(chat.id, to)
  }

  const answer = (to: NewChatPlace | null) => {
    if (!open) return
    const { chatId } = asked
    // Closed first: while the list is open it holds the focus, and a phone
    // shows its keyboard only for a focus inside the tap.
    flushSync(() => setOpen(false))
    caretIsFree.current = watchCaret()
    const start: NewChatStart = {
      workingDir: to ? (to.folders[0] ?? null) : undefined,
      noProject: to?.kind === 'none',
      ...pasted,
    }
    if (chatId === null) {
      if (to) saveNewChatNoProject(to.kind === 'none')
      onOpenDialog(start)
      return
    }
    if (!conversations.some((chat) => chat.id === chatId)) {
      if (hasPasted(pasted)) onStartAnother(start)
      return
    }
    const chat = unsentChat(conversations, chatId)
    if (chat && to) place(chat, to)
    if (hasPasted(pasted)) void addToDraft(chatId, pasted, drafts)
    const composerId = composerForSession(chatId)
    if (composerId !== null) requestComposerFocus(composerId)
  }

  /**
   * The window goes on to something else without an answer. What was pasted
   * here is kept: in this chat, which stays where it is, or, from the quick
   * dialog, in a new chat of its own.
   */
  const leave = () => {
    if (!open) return
    const { chatId } = asked
    // The caret goes with the window, not to the composer.
    caretIsFree.current = null
    closeNewChatPage(question)
    setOpen(false)
    if (!hasPasted(pasted)) return
    if (conversations.some((chat) => chat.id === chatId))
      void addToDraft(chatId as string, pasted, drafts, false)
    else onStartAnother({ noProject: false, ...pasted })
  }
  const latest = useRef({ show, leave, dismiss: () => {} })
  const [question] = useState<NewChatQuestion>(() => ({
    dismiss: () => latest.current.dismiss(),
    leave: () => latest.current.leave(),
  }))
  const mounted = useRef(false)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  // The request itself leaves the question, in one step with what it opens:
  // the window stays, only what is in it changes.
  const addProject = (source?: string) => {
    const { chatId } = asked
    requestPaletteOpen({
      page: 'add-project',
      ...(source === undefined ? {} : { source }),
      ...(chatId === null ? {} : { chatId }),
      // Back leads here again, with the projects as they are then.
      onBack: () => mounted.current && latest.current.show(chatId, true),
    })
  }

  // The pane goes away with the list open: what was pasted does not. A moment
  // later, because its composer is still registered while it goes away too.
  const unsaved = useRef<() => void>(() => {})
  unsaved.current = () => {
    if (!open || !hasPasted(pasted)) return
    const { chatId } = asked
    if (conversations.some((chat) => chat.id === chatId))
      queueMicrotask(() => void addToDraft(chatId as string, pasted, drafts))
    else onStartAnother({ noProject: false, ...pasted })
  }
  useEffect(() => () => unsaved.current(), [])

  const onPaste = (event: ClipboardEvent) => {
    const more = pastedFrom(event.clipboardData)
    if (!hasPasted(more)) return
    event.preventDefault()
    setPasted((before) => withPasted(before, more))
  }

  latest.current = {
    show,
    leave,
    dismiss: () => answer(marked?.place ?? null),
  }
  const afterClose = () => {
    if (asked.chatId === null) return
    const composerId = composerForSession(asked.chatId)
    if (caretIsFree.current?.() && composerId !== null)
      requestComposerFocus(composerId)
  }
  const closes = marked
    ? `${marked.own ? 'Keep' : 'Take'} ${marked.place.name}`
    : 'Close'
  const { problem } = picked

  return (
    <>
      <AskProjectSurface question={question} open={open} onClosed={afterClose}>
        <ProjectChoices
          open={open}
          groups={groups}
          sources={sources}
          matched={matched || sources.length > 0}
          query={query}
          onQueryChange={setQuery}
          onChoose={answer}
          onAddProject={addProject}
          onBack={() => requestPaletteOpen()}
          onClose={question.dismiss}
          onPaste={onPaste}
          status={
            hasPasted(pasted) ? 'What you pasted goes into your message.' : null
          }
          escapeLabel={closes}
          phone={phone}
        />
      </AskProjectSurface>
      {problem && problem.chatId === shownId && !open ? (
        <PickedProjectNotice
          problem={problem}
          onChoose={() => show(problem.chatId, true)}
          onDismiss={picked.clearProblem}
        />
      ) : null}
    </>
  )
}
