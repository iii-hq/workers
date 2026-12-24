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
import type { FileMentionRef } from './file-mention-token'
import { bringIde, type IdeState, readIdeState } from './ide-setup'
import { requestPanelOpen } from './panel-context'
import { getExtPage } from './ui-slots'

// A newer intent in ANY chat supersedes an older confirmation.
let latestFileIntent = 0
/** Lets the click before this one go, which still waits for the IDE. */
let supersede = () => {}

export const FileNavigationContext = createContext<
  | ((ref: FileMentionRef, messageId?: string) => void | Promise<void>)
  | undefined
>(undefined)
export const FileMessageContext = createContext<string | undefined>(undefined)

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
  if (ref.path.startsWith('/')) return ref.path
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
  const named = folder ? { path: ref.path.replace(/\/+$/, '') } : ref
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
  requestPanelOpen({
    pageId: 'ide',
    context: {
      type: 'file',
      path,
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
  workingDir,
  enabled,
  messages,
  historyComplete = false,
  children,
}: {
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
      const directory =
        messageId && messages
          ? (directories.get(messageId) ?? { path: null, recorded: true })
          : { path: workingDir, recorded: messages === undefined }
      const { folder, path } = resolveReference(ref, directory.path)
      if (!ref.path.startsWith('/') && !directory.recorded) {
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
      openChatFile({ ...ref, path: folder ? `${path}/` : path }, null)
    },
    [workingDir, enabled, directories, messages, confirm],
  )
  return (
    <FileNavigationContext.Provider value={open}>
      {children}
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
