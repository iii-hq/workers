import { useCallback, useEffect, useRef, useState } from 'react'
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

/**
 * Take chats out of the ADE, one export at a time. A chat need not be open:
 * the exporter reads the transcript it is missing.
 */
export function useChatExport(
  conversations: readonly Conversation[],
): ChatExport {
  const [status, setStatus] = useState<ChatExportStatusValue>({ state: 'idle' })
  const [running, setRunning] = useState(false)
  const active = useRef<AbortController | null>(null)
  const timer = useRef<number | undefined>(undefined)

  useEffect(() => () => window.clearTimeout(timer.current), [])

  const start = useCallback(
    async (job: ChatExportJob) => {
      if (active.current) return
      const conversation =
        job.kind === 'all'
          ? undefined
          : conversations.find((item) => item.id === job.id)
      if (job.kind !== 'all' && !conversation) {
        // Deleted since the menu opened, or since its export failed.
        setStatus({ state: 'idle' })
        return
      }
      const run = new AbortController()
      active.current = run
      setRunning(true)
      setStatus({ state: 'idle' })
      window.clearTimeout(timer.current)
      let progress: ExportAllProgress | undefined
      let shown = false
      const show = () => setStatus({ state: 'running', job, progress })
      timer.current = window.setTimeout(() => {
        shown = true
        show()
      }, PROGRESS_DELAY_MS)

      let end: ChatExportStatusValue = { state: 'idle' }
      try {
        let missing: string[] = []
        if (job.kind === 'all') {
          const result = await exportAllChats({
            signal: run.signal,
            onProgress: (next) => {
              progress = next
              if (shown && !run.signal.aborted) show()
            },
          })
          // Cancel in the last moment still means no file.
          run.signal.throwIfAborted()
          saveBlob(result.blob, result.filename)
          missing = result.missing
        } else if (conversation) {
          if (job.kind === 'copy') await copyChat(conversation)
          else if (job.kind === 'download') await downloadChat(conversation)
          else missing = await downloadChatWithSubagents(conversation)
        }
        if (missing.length > 0) end = { state: 'incomplete', job, missing }
        else if (job.kind === 'copy') end = { state: 'copied' }
      } catch (cause) {
        if (!run.signal.aborted) {
          end = { state: 'failed', job, message: errText(cause) }
        }
      }
      // Cancelled: its place may already be another export's.
      if (active.current !== run) return
      active.current = null
      setRunning(false)
      window.clearTimeout(timer.current)
      setStatus(end)
      if (end.state === 'copied') {
        timer.current = window.setTimeout(
          () => setStatus({ state: 'idle' }),
          COPIED_MS,
        )
      }
    },
    [conversations],
  )

  const cancel = useCallback(() => {
    active.current?.abort()
    active.current = null
    window.clearTimeout(timer.current)
    setRunning(false)
    setStatus({ state: 'idle' })
  }, [])

  const dismiss = useCallback(() => setStatus({ state: 'idle' }), [])

  return {
    status,
    running,
    start: useCallback((job: ChatExportJob) => void start(job), [start]),
    cancel,
    dismiss,
  }
}
