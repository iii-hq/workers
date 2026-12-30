import { useCallback, useSyncExternalStore } from 'react'
import { errText } from '@/lib/errors'
import { type ExportAllProgress, exportAllChats } from '@/lib/export-all'
import { copyChat, downloadChat } from '@/lib/export-chat'
import { downloadChatWithSubagents } from '@/lib/export-session-full'
import { saveBlob } from '@/lib/save-blob'
import type { Conversation } from '@/types/chat'

export type ChatExportKind = 'copy' | 'download' | 'download-with-subagents'
export type ChatExportJob =
  | { kind: ChatExportKind; id: string }
  | { kind: 'all' }

/** A short export ends before this, so its progress never flashes by. */
const PROGRESS_DELAY_MS = 400
/** How long "Chat copied" stays: nothing else shows that a copy worked. */
const COPIED_MS = 2_000

export type ChatExportStatusValue =
  | { state: 'idle' }
  | { state: 'running'; job: ChatExportJob; progress?: ExportAllProgress }
  | { state: 'copied' }
  /** The file was saved without these chats, sub-agents or files. */
  | { state: 'incomplete'; job: ChatExportJob; missing: string[] }
  | { state: 'failed'; job: ChatExportJob; message: string }

export interface ChatExport {
  status: ChatExportStatusValue
  /** An export runs, on show or not yet. */
  running: boolean
  start: (job: ChatExportJob) => void
  cancel: () => void
  dismiss: () => void
}

interface Snapshot {
  status: ChatExportStatusValue
  running: boolean
}

/*
 * The one export of this tab. It lives outside React: a pane unmounts when
 * another workspace tab opens, and neither a long export nor what it says at
 * its end may be lost with it.
 */
const IDLE: Snapshot = { status: { state: 'idle' }, running: false }
let snapshot = IDLE
let active: AbortController | null = null
let timer: ReturnType<typeof setTimeout> | undefined
const listeners = new Set<() => void>()

function set(next: Snapshot): void {
  snapshot = next
  for (const listener of [...listeners]) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Stop a running export, and take away what the last one said. */
export function resetChatExport(): void {
  active?.abort()
  active = null
  clearTimeout(timer)
  set(IDLE)
}

const dismiss = () => set({ ...snapshot, status: { state: 'idle' } })

/** Runs the job; answers with the names of what its file is without. */
async function runJob(
  job: ChatExportJob,
  conversation: Conversation | undefined,
  signal: AbortSignal,
  onProgress: (progress: ExportAllProgress) => void,
): Promise<string[]> {
  if (job.kind === 'all') {
    const result = await exportAllChats({ signal, onProgress })
    // Cancel in the last moment still means no file.
    signal.throwIfAborted()
    saveBlob(result.blob, result.filename)
    return result.missing
  }
  if (!conversation) return []
  if (job.kind === 'download-with-subagents') {
    return downloadChatWithSubagents(conversation)
  }
  await (job.kind === 'copy'
    ? copyChat(conversation)
    : downloadChat(conversation))
  return []
}

async function startExport(
  job: ChatExportJob,
  conversation: Conversation | undefined,
): Promise<void> {
  if (active) return
  const run = new AbortController()
  active = run
  clearTimeout(timer)
  set({ status: { state: 'idle' }, running: true })

  let progress: ExportAllProgress | undefined
  let shown = false
  const show = () => {
    if (active === run) {
      set({ status: { state: 'running', job, progress }, running: true })
    }
  }
  timer = setTimeout(() => {
    shown = true
    show()
  }, PROGRESS_DELAY_MS)

  let status: ChatExportStatusValue = { state: 'idle' }
  try {
    const missing = await runJob(job, conversation, run.signal, (next) => {
      progress = next
      if (shown) show()
    })
    if (missing.length > 0) status = { state: 'incomplete', job, missing }
    else if (job.kind === 'copy') status = { state: 'copied' }
  } catch (cause) {
    status = { state: 'failed', job, message: errText(cause) }
  }
  // Cancelled: its place may already be another export's.
  if (active !== run) return
  active = null
  clearTimeout(timer)
  set({ status, running: false })
  if (status.state === 'copied') timer = setTimeout(dismiss, COPIED_MS)
}

/**
 * Take chats out of the ADE, one export at a time. A chat need not be open:
 * the exporter reads its transcript from the store.
 */
export function useChatExport(
  conversations: readonly Conversation[],
): ChatExport {
  const { status, running } = useSyncExternalStore(
    subscribe,
    () => snapshot,
    () => IDLE,
  )
  const start = useCallback(
    (job: ChatExportJob) => {
      const conversation =
        job.kind === 'all'
          ? undefined
          : conversations.find((item) => item.id === job.id)
      // Deleted since the menu opened, or since its export failed.
      if (job.kind !== 'all' && !conversation) dismiss()
      else void startExport(job, conversation)
    },
    [conversations],
  )
  return { status, running, start, cancel: resetChatExport, dismiss }
}
