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
import { MOBILE_LAYOUT_QUERY } from '@/hooks/use-media-query'
import type { Message } from '@/types/chat'
import type { PanelOpenRequest } from '@/types/injectable-ui'
import { attachToComposer, composerForSession } from './composer-insert'
import {
  type DownloadOptions,
  downloadFile,
  readFileBlob,
} from './download-file'
import { loadFileLinkTarget } from './file-link-target'
import type { FileMentionRef } from './file-mention-token'
import {
  type FileLinkOrigin,
  leaveFileWindowChat,
  openFileWindow,
} from './file-window'
import { lastChangeOf } from './last-change'
import { requestPanelOpen } from './panel-context'
import { getExtPage, getWorkerPagesOff, WORKER_PAGES_OFF } from './ui-slots'

// A newer intent in ANY chat supersedes an older confirmation.
let latestFileIntent = 0

export const FileNavigationContext = createContext<
  | ((ref: FileMentionRef, messageId?: string) => void | Promise<void>)
  | undefined
>(undefined)
export const FileMessageContext = createContext<string | undefined>(undefined)

/** Where a reference points. `relative`: from its message's folder, when the
    file is in it. */
export interface FileLinkPlace {
  path: string
  relative: string | null
  /** What a message of the chat calls it: `relative` only while the chat still
      works in that folder, else it would name a file of the new one. */
  name: string
}

/** What the menu of a file link does besides opening the file. */
export interface FileLinkActions {
  /** Puts the file into this chat's message, unsent. False when its message
      box isn't there to take it. */
  attach: (file: File) => boolean
  /** Opens what this chat changed in the file last. Null when it didn't. */
  findDiff: (
    ref: FileMentionRef,
    messageId?: string,
  ) => Promise<(() => void) | null>
  /** Throws when the reference names no file, or its folder isn't known. */
  locate: (ref: FileMentionRef, messageId?: string) => FileLinkPlace
  /** Hands the path to `take`, which reads the file, once it's sure that the
      person means it. */
  withFile: (
    ref: FileMentionRef,
    messageId: string | undefined,
    verb: string,
    take: (path: string) => Promise<void>,
  ) => Promise<void>
}

const FileLinkActionsContext = createContext<FileLinkActions | undefined>(
  undefined,
)

export interface FileDirectory {
  path: string | null
  recorded: boolean
}

/** Scope markers are durable transcript facts, unlike the current chat folder.
 * A paged transcript can recover its first segment from previousPath. Missing
 * provenance is kept explicit and requires confirmation, not silent rebasing.
 * Only a complete, uncompacted history proves an unchanged initial folder. */
export function messageFileDirectories(
  messages: readonly Message[],
  currentDir: string | null,
  historyComplete = false,
): Map<string, FileDirectory> {
  const first = messages.find(
    (m) => m.role === 'system' && m.kind === 'working-dir' && m.scope,
  )
  const compacted = messages.some(
    (message) => message.role === 'system' && message.kind === 'compaction',
  )
  let directory: FileDirectory =
    first?.role === 'system' && first.scope
      ? { path: first.scope.previousPath ?? null, recorded: true }
      : { path: currentDir, recorded: historyComplete && !compacted }
  const result = new Map<string, FileDirectory>()
  for (const message of messages) {
    if (
      message.role === 'system' &&
      message.kind === 'working-dir' &&
      message.scope
    ) {
      directory = { path: message.scope.path, recorded: true }
    }
    result.set(message.id, directory)
  }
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

function relativePath(path: string, folder: string | null): string | null {
  const root = folder?.replace(/\/+$/, '')
  if (!root || !path.startsWith(`${root}/`)) return null
  const rest = path.slice(root.length + 1).replace(/^(?:\.\/)+/, '')
  // `..` can lead out of the folder, or through a link anywhere.
  return rest.split('/').includes('..') ? null : rest
}

function noIde(thenWhat: string): string {
  return `The IDE is not available. ${
    getWorkerPagesOff()
      ? `${WORKER_PAGES_OFF.title}. ${WORKER_PAGES_OFF.description}`
      : `Enable or reconnect its worker, then ${thenWhat}.`
  }`
}

/** On a phone the panel already fills the screen, a swipe from the chat. */
function opensInWindow(): boolean {
  return (
    loadFileLinkTarget() === 'window' &&
    !window.matchMedia?.(MOBILE_LAYOUT_QUERY).matches
  )
}

/**
 * The composer and transcript share the same IDE entry point. With `origin`,
 * the chat the link was clicked in, the file opens where the person chose;
 * without it, always in the panel.
 */
export function openChatFile(
  ref: FileMentionRef,
  workingDir: string | null,
  origin?: FileLinkOrigin,
) {
  latestFileIntent += 1
  const path = resolveChatFile(ref, workingDir)
  const homePath = path.startsWith('~/') ? path : undefined
  const request: PanelOpenRequest = {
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
  }
  if (origin && opensInWindow()) openFileWindow(request, origin)
  else requestPanelOpen(request)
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
  /** The chat the links are in: a file's window closes with it. */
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
  // biome-ignore lint/correctness/useExhaustiveDependencies: a changed scope cancels the old confirmation
  useEffect(() => {
    requestSeq.current += 1
    return () => {
      requestSeq.current += 1
    }
  }, [workingDir, enabled])
  useEffect(() => {
    if (chatId === undefined) return
    return () => leaveFileWindowChat(chatId)
  }, [chatId])
  const directories = useMemo(
    () => messageFileDirectories(messages ?? [], workingDir, historyComplete),
    [messages, workingDir, historyComplete],
  )
  const directoryOf = useCallback(
    (messageId?: string): FileDirectory =>
      messageId && messages
        ? (directories.get(messageId) ?? { path: null, recorded: true })
        : { path: workingDir, recorded: messages === undefined },
    [directories, messages, workingDir],
  )
  const open = useCallback(
    async (ref: FileMentionRef, messageId?: string) => {
      const sequence = ++requestSeq.current
      const intent = ++latestFileIntent
      // Read now: the question below takes the focus.
      const opener = document.activeElement
      if (!enabled)
        throw new Error('File navigation is disabled for this conversation.')
      if (!getExtPage('ide')) {
        throw new Error(noIde('click this reference again'))
      }
      const directory = directoryOf(messageId)
      const path = resolveChatFile(ref, directory.path)
      if (!standsAlone(ref) && !directory.recorded) {
        const accepted = await confirm({
          title: 'Confirm the folder for this reference',
          description: `This message has no recorded working folder. Open ${path} using the conversation's current folder? The file is the current disk version, not a historical snapshot.`,
          confirmLabel: 'Open file',
          // The window takes the focus; the closing question must not take it back.
          returnFocus: opensInWindow() ? 'cancel' : 'always',
        })
        if (
          !accepted ||
          sequence !== requestSeq.current ||
          intent !== latestFileIntent
        )
          return
        if (!getExtPage('ide'))
          throw new Error(
            'The IDE disconnected. Reconnect its worker and try again.',
          )
      }
      openChatFile(ref, directory.path, { chatId, workingDir, opener })
    },
    [chatId, workingDir, enabled, directoryOf, confirm],
  )
  const actions = useMemo<FileLinkActions>(() => {
    const locate: FileLinkActions['locate'] = (ref, messageId) => {
      const directory = directoryOf(messageId)
      // `./` says nothing about the place, and no list of files has it.
      const path = resolveChatFile(ref, directory.path).replace(
        /\/(?:\.\/)+/g,
        '/',
      )
      const relative = relativePath(path, directory.path)
      const moved = directory.path !== workingDir
      return { path, relative, name: moved ? path : (relative ?? path) }
    }
    return {
      attach: (file) => {
        const box = chatId === undefined ? null : composerForSession(chatId)
        if (box === null) return false
        attachToComposer([file], box)
        return true
      },
      findDiff: async (ref, messageId) => {
        if (!enabled || chatId === undefined || !getExtPage('ide')) return null
        const changed = await lastChangeOf(locate(ref, messageId).path, chatId)
        if (!changed) return null
        const { path, ...turn } = changed
        return () =>
          requestPanelOpen({
            pageId: 'ide',
            context: { type: 'file', path, turn },
          })
      },
      locate,
      withFile: async (ref, messageId, verb, take) => {
        if (!enabled)
          throw new Error('File navigation is disabled for this conversation.')
        // Its worker reads the bytes, with the same permissions as for opening.
        if (!getExtPage('ide')) {
          throw new Error(noIde('try again'))
        }
        const { path } = locate(ref, messageId)
        if (!standsAlone(ref) && !directoryOf(messageId).recorded) {
          const accepted = await confirm({
            title: 'Confirm the folder for this reference',
            description: `This message has no recorded working folder. ${verb} ${path} using the conversation's current folder? The file is the current disk version, not a historical snapshot.`,
            confirmLabel: `${verb} file`,
          })
          if (!accepted) return
        }
        await take(path)
      },
    }
  }, [chatId, workingDir, enabled, directoryOf, confirm])
  return (
    <FileNavigationContext.Provider value={open}>
      <FileLinkActionsContext.Provider value={actions}>
        {children}
      </FileLinkActionsContext.Provider>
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

/** The menu's actions, for the message the link is in. */
export function useFileLinkActions() {
  const actions = useContext(FileLinkActionsContext)
  const messageId = useContext(FileMessageContext)
  return useMemo(
    () =>
      actions && {
        attach: actions.attach,
        findDiff: (ref: FileMentionRef) => actions.findDiff(ref, messageId),
        locate: (ref: FileMentionRef) => actions.locate(ref, messageId),
        /** Saves the file on the computer the browser runs on. */
        download: (ref: FileMentionRef, options?: DownloadOptions) =>
          actions.withFile(ref, messageId, 'Download', (path) =>
            downloadFile(path, options),
          ),
        /** The picture's bytes; null when the person said no, or left. */
        picture: async (
          ref: FileMentionRef,
          type: string,
          options?: DownloadOptions,
        ) => {
          let picture: Blob | null = null
          await actions.withFile(ref, messageId, 'Open', async (path) => {
            picture = await readFileBlob(path, type, options)
          })
          return picture as Blob | null
        },
      },
    [actions, messageId],
  )
}
