import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
} from 'react'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import type { Message } from '@/types/chat'
import { agentFolders } from './agent-folders'
import type { FileMentionRef } from './file-mention-token'
import { findChatFile, SeveralFilesError } from './find-chat-file'
import { bringIde, type IdeState, readIdeState } from './ide-setup'
import { requestPanelOpen } from './panel-context'
import { fetchCallArguments } from './sessions/api'
import { subAgentFolders } from './sub-agent-folders'
import { getExtPage, getWorkerPagesOff, WORKER_PAGES_OFF } from './ui-slots'

// A newer intent in ANY chat supersedes an older confirmation.
let latestFileIntent = 0
/** Lets the click before this one go, which still waits for the IDE. */
let supersede = () => {}

export const FileNavigationContext = createContext<
  | ((ref: FileMentionRef, messageId?: string) => void | Promise<void>)
  | undefined
>(undefined)
/** Whether files open from here at all: only in a chat of a real engine. */
export const FilesOpenContext = createContext(false)
export const FileMessageContext = createContext<string | undefined>(undefined)

export interface FileDirectory {
  path: string | null
  recorded: boolean
}

/** The turn in the id of a step's entry, `e_<turn>_<step>_assistant`. */
const TURN_OF_STEP = /^e_(.+)_\d+_assistant(?::|$)/

/**
 * The folder each message's relative paths are about.
 *
 * What the harness recorded with a step counts: for the step itself, and for
 * the person's message it answers. Markers of a folder change say it for what
 * lies between, but only while the page is open, they are not saved. Without
 * either, the chat's current folder is taken only when all of an uncompacted
 * history is here and nothing in it names another one. Otherwise the person is
 * asked.
 */
export function messageFileDirectories(
  messages: readonly Message[],
  currentDir: string | null,
  historyComplete = false,
): Map<string, FileDirectory> {
  const uncertain = messages.some(
    (message) =>
      (message.role === 'system' &&
        (message.kind === 'compaction' ||
          (message.kind === 'working-dir' && message.scope))) ||
      (message.root !== undefined && message.root !== currentDir),
  )
  const assumed = { path: currentDir, recorded: historyComplete && !uncertain }
  const unknown = { path: currentDir, recorded: false }
  const result = new Map<string, FileDirectory>()
  /** The last folder something named, and whether it was a marker. */
  let known: { path: string | null; marked: boolean } | undefined
  let lastStep: { turn: string | undefined; root: string | null } | undefined
  /** The messages since then, which nothing has settled yet. */
  let open: Message[] = []
  const settle = (path: string | null, certain: boolean, thenAsked = false) => {
    let next = thenAsked ? 'user' : ''
    for (const message of open.reverse()) {
      // A message of the person right before another one got no answer: its
      // turn failed or was stopped, and the folder may have changed since.
      const unanswered = message.role === 'user' && next === 'user'
      const guess = unanswered ? unknown : assumed
      result.set(message.id, certain ? { path, recorded: true } : guess)
      if (message.role !== 'system') next = message.role
    }
    open = []
  }
  for (const message of messages) {
    if (
      message.role === 'system' &&
      message.kind === 'working-dir' &&
      message.scope
    ) {
      const { path, previousPath = known?.path ?? null } = message.scope
      if (known?.marked) settle(known.path, true)
      else settle(previousPath, !known || known.path === previousPath)
      known = { path, marked: true }
      result.set(message.id, { path, recorded: true })
    } else if (message.root !== undefined) {
      const { root } = message
      const own = { path: root, recorded: true }
      const turn = TURN_OF_STEP.exec(message.id)?.[1]
      // The step answers the last message of the person before it.
      let asked = open.length - 1
      while (asked >= 0 && open[asked].role === 'system') asked -= 1
      const answers = open[asked]?.role === 'user'
      if (answers) {
        // One sent while this turn moved to another folder was written before
        // the move, but is only read after it.
        const moving =
          turn !== undefined &&
          lastStep?.turn === turn &&
          lastStep.root !== root
        result.set(open[asked].id, moving ? unknown : own)
        open.splice(asked, 1)
      }
      settle(root, known?.path === root, answers)
      known = { path: root, marked: false }
      lastStep = { turn, root }
      result.set(message.id, own)
    } else {
      open.push(message)
    }
  }
  if (known) settle(known.path, known.marked || known.path === currentDir)
  else settle(null, false)
  return result
}

/** A path that needs no folder. What `~/` stands for, only the IDE's worker
    knows: it may run on another machine than this console. */
function standsAlone({ path, inFolder }: FileMentionRef): boolean {
  return path.startsWith('/') || (path.startsWith('~/') && !inFolder)
}

/** Validate a local path and its coordinates without bypassing worker-side authorization. */
export function resolveChatFile(
  ref: FileMentionRef,
  workingDir: string | null,
): string {
  if (
    !ref.path ||
    ref.path.endsWith('/') ||
    ref.path.includes('\\') ||
    ref.path.startsWith('//') ||
    /^[a-z][a-z\d+.-]*:/i.test(ref.path) ||
    Array.from(ref.path).some(
      (char) => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127,
    )
  ) {
    throw new Error(
      'This is not a supported local file path. Use an absolute Unix path or a workspace-relative file.',
    )
  }
  if (
    (ref.range &&
      (!Number.isSafeInteger(ref.range.from) ||
        !Number.isSafeInteger(ref.range.to) ||
        ref.range.from < 1 ||
        ref.range.to < ref.range.from)) ||
    (ref.column !== undefined &&
      (!Number.isSafeInteger(ref.column) || ref.column < 1))
  ) {
    throw new Error('The file reference has an invalid line range or column.')
  }
  if (standsAlone(ref)) return ref.path
  if (!workingDir?.startsWith('/')) {
    throw new Error(
      'The original folder for this reference is unavailable. Use an absolute file path or select the correct conversation folder and try again.',
    )
  }
  // Do not collapse .. client-side: symlink traversal belongs to the worker,
  // which canonicalizes and enforces its existing filesystem permissions.
  return `${workingDir.replace(/\/+$/, '')}/${ref.path}`
}

/** A folder's path ends in a slash, like `#file(src/)`. */
function resolveReference(
  ref: FileMentionRef,
  workingDir: string | null,
): { folder: boolean; path: string } {
  const folder = ref.path.endsWith('/')
  // Only for a file does the IDE know what `~/` stands for.
  const named = folder
    ? { path: ref.path.replace(/\/+$/, ''), inFolder: true }
    : ref
  return { folder, path: resolveChatFile(named, workingDir) }
}

/** The composer and transcript share the same IDE entry point. */
export function openChatFile(ref: FileMentionRef, workingDir: string | null) {
  latestFileIntent += 1
  const { folder, path } = resolveReference(ref, workingDir)
  if (folder) {
    requestPanelOpen({ pageId: 'ide', context: { type: 'folder', path } })
    return
  }
  const homePath = path.startsWith('~/') ? path : undefined
  requestPanelOpen({
    pageId: 'ide',
    context: {
      type: 'file',
      // For an IDE from before `homePath`: it looks where it did.
      path:
        homePath && workingDir
          ? resolveChatFile({ ...ref, inFolder: true }, workingDir)
          : path,
      ...(homePath ? { homePath } : {}),
      ...(ref.range ? { line: ref.range.from, endLine: ref.range.to } : {}),
      ...(ref.column ? { column: ref.column } : {}),
    },
  })
}

/** The worker is more than a viewer: `shell::*` and `coder::*` come with it. */
const IDE_BRINGS =
  "With it, this project's agents also get functions to run commands and to read and change files."
/** Asked before the IDE is added or started for a clicked file. */
const IDE_OFFER = {
  absent: {
    title: 'Add the IDE to open files?',
    description: `Files open in the IDE beside the chat. Its worker is not in this project yet. It is added to the project and stays there. ${IDE_BRINGS}`,
    confirmLabel: 'Add the IDE',
  },
  stopped: {
    title: 'Start the IDE to open files?',
    description: `Files open in the IDE beside the chat. Its worker is in this project, but it is not running. ${IDE_BRINGS}`,
    confirmLabel: 'Start the IDE',
  },
}

/**
 * Whether the IDE is there to open in, after asking to add or start it where
 * that is needed. `current` turns false when a newer click took over.
 */
async function ideReady(
  confirm: ReturnType<typeof useConfirm>['confirm'],
  current: () => boolean,
  superseded: Promise<void>,
): Promise<boolean> {
  let agreed: IdeState | null = null
  while (!getExtPage('ide')) {
    let failure: string
    try {
      const state = await Promise.race([readIdeState(), superseded])
      if (!state || !current()) return false
      // Trying again asks too when it now takes something not agreed to yet.
      if ((state === 'absent' || state === 'stopped') && state !== agreed) {
        if (!(await confirm(IDE_OFFER[state])) || !current()) return false
        agreed = state
      }
      await Promise.race([bringIde(state), superseded])
      return current()
    } catch (error) {
      failure = error instanceof Error ? error.message : String(error)
    }
    if (!current()) return false
    const again = await confirm({
      title: 'The IDE did not open',
      description: failure,
      confirmLabel: 'Try again',
    })
    if (!again || !current()) return false
  }
  return current()
}

/** Provide message-scoped opening with explicit provenance checks and cancellable confirmation. */
export function ChatFileNavigation({
  chatId,
  workingDir,
  enabled,
  messages,
  historyComplete = false,
  children,
}: {
  /** The chat the links are in. */
  chatId?: string
  workingDir: string | null
  enabled: boolean
  messages?: readonly Message[]
  /** True only after all transcript pages have loaded. Compaction still invalidates inference. */
  historyComplete?: boolean
  children: ReactNode
}) {
  const { confirm, dialog } = useConfirm()
  const requestSeq = useRef(0)
  const mounted = useRef(true)
  const folderNow = useRef(workingDir)
  folderNow.current = workingDir
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a changed scope cancels the old confirmation
  useEffect(() => {
    requestSeq.current += 1
    return () => {
      requestSeq.current += 1
    }
  }, [workingDir, enabled])
  const directories = useMemo(
    () => messageFileDirectories(messages ?? [], workingDir, historyComplete),
    [messages, workingDir, historyComplete],
  )
  const open = useCallback(
    async (ref: FileMentionRef, messageId?: string) => {
      const sequence = ++requestSeq.current
      const intent = ++latestFileIntent
      supersede()
      const superseded = new Promise<void>((resolve) => {
        supersede = resolve
      })
      if (!enabled)
        throw new Error('File navigation is disabled for this conversation.')
      if (!getExtPage('ide') && getWorkerPagesOff()) {
        throw new Error(
          `The IDE is not available. ${WORKER_PAGES_OFF.title}. ${WORKER_PAGES_OFF.description}`,
        )
      }
      const written =
        messageId && messages
          ? (directories.get(messageId) ?? { path: null, recorded: true })
          : { path: workingDir, recorded: messages === undefined }
      // Written before the chat had a folder: the one it has now is a guess.
      const directory =
        written.path === null && workingDir !== null
          ? { path: workingDir, recorded: false }
          : written
      const { folder, path } = resolveReference(ref, directory.path)
      const alone = standsAlone(folder ? { ...ref, inFolder: true } : ref)
      if (!alone && !directory.recorded) {
        const accepted = await confirm({
          title: 'Confirm the folder for this reference',
          description: `This message has no recorded working folder. Open ${path} using the conversation's current folder?${folder ? '' : ' The file is the current disk version, not a historical snapshot.'}`,
          confirmLabel: folder ? 'Open folder' : 'Open file',
        })
        if (
          !accepted ||
          sequence !== requestSeq.current ||
          intent !== latestFileIntent
        )
          return
      }
      // The path is settled: the chat's folder may change while the IDE comes.
      const current = () => mounted.current && intent === latestFileIntent
      if (!(await ideReady(confirm, current, superseded))) return
      let found = path
      // A picked file, or one a tool call wrote, is that one or none: another of
      // its name would be the wrong file.
      if (!folder && !alone && !ref.inFolder && directory.path) {
        const worked = () =>
          agentFolders(messages ?? [], messageId, async (entryIds) =>
            chatId ? fetchCallArguments(chatId, entryIds) : new Map(),
          )
        const at =
          messages?.find((message) => message.id === messageId)?.createdAt ??
          Number.POSITIVE_INFINITY
        const one = await findChatFile(
          ref.path,
          directory.path,
          undefined,
          worked,
          chatId ? () => subAgentFolders(chatId, at) : undefined,
        ).catch((error) => {
          // Another link was clicked meanwhile: no menu of this one any more.
          if (!current()) return null
          // The search looks in the folder the chat has now.
          if (
            error instanceof SeveralFilesError &&
            error.more &&
            directory.path !== folderNow.current
          ) {
            const { files, root, path } = error
            throw new SeveralFilesError(files, root, 'elsewhere', path)
          }
          throw error
        })
        if (one === null || !current()) return
        found = one
      }
      openChatFile(
        { ...ref, path: folder ? `${found}/` : found },
        // Only for what an IDE from before `homePath` looks at.
        found.startsWith('~/') ? directory.path : null,
      )
    },
    [chatId, workingDir, enabled, directories, messages, confirm],
  )
  return (
    <FileNavigationContext.Provider value={open}>
      <FilesOpenContext.Provider value={enabled}>
        {children}
      </FilesOpenContext.Provider>
      {dialog}
    </FileNavigationContext.Provider>
  )
}

/** Keep the exact originating message even through nested Markdown renders. */
export function useOpenMessageFile() {
  const open = useContext(FileNavigationContext)
  const messageId = useContext(FileMessageContext)
  return open ? (ref: FileMentionRef) => open(ref, messageId) : undefined
}
