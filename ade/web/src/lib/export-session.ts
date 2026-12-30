/**
 * Renders a `Conversation` as a markdown transcript and starts a browser
 * download. Designed so the resulting `.md` file can be pasted into another
 * AI for analysis — role-prefixed messages, function calls as fenced JSON,
 * attachments listed by metadata only (no base64 payload).
 */

import { saveBlob } from '@/lib/save-blob'
import { fetchTranscript } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type {
  Attachment,
  Conversation,
  FunctionCallMessage,
  Message,
} from '@/types/chat'

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return `${bytes} B`
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export function formatTimestamp(ms: number): string {
  try {
    return new Date(ms).toISOString()
  } catch {
    return String(ms)
  }
}

/** Best-effort pretty JSON; falls back to `String(value)` on circular refs / BigInt. */
function formatJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

function renderAttachments(attachments: readonly Attachment[]): string {
  // dataUrl is intentionally omitted — base64 payloads would balloon the
  // markdown and aren't useful for an AI doing transcript analysis.
  // A picture read without its bytes has no size to name.
  const items = attachments.map(
    (a) =>
      `\`${a.name}\` (${a.type || 'unknown'}${a.size > 0 ? `, ${formatBytes(a.size)}` : ''})`,
  )
  return `**Attachments:** ${items.join(', ')}`
}

function renderMessage(message: Message): string {
  switch (message.role) {
    case 'user': {
      const parts: string[] = ['## User', message.content || '_(empty)_']
      if (message.attachments && message.attachments.length > 0) {
        parts.push('', renderAttachments(message.attachments))
      }
      return parts.join('\n')
    }
    case 'assistant': {
      const meta: string[] = []
      if (message.model) meta.push(message.model)
      const header =
        meta.length > 0 ? `## Assistant (${meta.join(', ')})` : '## Assistant'
      const pictures = message.pictures ?? []
      const parts = [header]
      if (message.content || pictures.length === 0) {
        parts.push(message.content || '_(empty)_')
      }
      if (pictures.length > 0) parts.push('', renderAttachments(pictures))
      return parts.join('\n')
    }
    case 'thought': {
      return `## Thought\n${message.content || '_(empty)_'}`
    }
    case 'function-call': {
      return renderFunctionCall(message)
    }
    case 'system': {
      const tone = message.tone ? ` — ${message.tone}` : ''
      const kind =
        message.kind === 'compaction'
          ? ' (compaction)'
          : message.kind === 'turn-failure'
            ? ' (turn failure)'
            : message.kind === 'working-dir'
              ? ' (working directory)'
              : message.kind === 'skills'
                ? ' (skill index)'
                : message.kind === 'model-note'
                  ? ' (note to the model)'
                  : ''
      const note = message.note?.text.trim()
      const body = note
        ? `${message.content}\n\n\`\`\`text\n${note}\n\`\`\``
        : message.content || '_(empty)_'
      return `## System${tone}${kind}\n${body}`
    }
  }
}

function renderFunctionCall(message: FunctionCallMessage): string {
  const status = message.pendingApproval
    ? ' (pending approval)'
    : message.running
      ? ' (calling)'
      : ''
  const parts: string[] = [
    `## Call — ${message.functionId}${status}`,
    '**Input:**',
    '```json',
    formatJson(message.input),
    '```',
  ]
  if (message.output !== undefined) {
    parts.push('**Output:**', '```json', formatJson(message.output), '```')
  }
  return parts.join('\n')
}
/** Transcript body shared by the single-session and sub-agent exporters. */
export function messagesToMarkdown(messages: Message[]): string {
  return messages.map(renderMessage).join('\n\n')
}

/** What an export says of a chat; a listed session has as much. */
export type ExportedChat = Pick<
  Conversation,
  'id' | 'title' | 'model' | 'createdAt' | 'updatedAt' | 'messages'
>

export function conversationToMarkdown(
  conversation: ExportedChat,
  subagentCount?: number,
): string {
  const header: string[] = [
    `# Session: ${conversation.title}`,
    '',
    `- ID: \`${conversation.id}\``,
    `- Created: ${formatTimestamp(conversation.createdAt)}`,
    `- Updated: ${formatTimestamp(conversation.updatedAt)}`,
    ...(conversation.model ? [`- Model: \`${conversation.model}\``] : []),
    `- Message count: ${conversation.messages.length}`,
    ...(subagentCount !== undefined ? [`- Sub-agents: ${subagentCount}`] : []),
    '',
    '---',
    '',
  ]

  if (conversation.messages.length === 0) {
    return `${header.join('\n')}_(no messages)_\n`
  }

  const body = messagesToMarkdown(conversation.messages)
  return `${header.join('\n')}${body}\n`
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n)
}

export function timestampSlug(now: Date = new Date()): string {
  const y = now.getFullYear()
  const m = pad2(now.getMonth() + 1)
  const d = pad2(now.getDate())
  const hh = pad2(now.getHours())
  const mm = pad2(now.getMinutes())
  return `${y}${m}${d}-${hh}${mm}`
}

export function buildExportFilename(
  conversation: Conversation,
  suffix?: string,
): string {
  const shortId = conversation.id.slice(0, 8) || 'session'
  const tag = suffix ? `-${suffix}` : ''
  return `iii-session-${shortId}${tag}-${timestampSlug()}.md`
}

export function startMarkdownDownload(
  markdown: string,
  filename: string,
): void {
  saveBlob(
    new Blob([markdown], { type: 'text/markdown;charset=utf-8' }),
    filename,
  )
}

/**
 * The conversation with every message, for a reader that needs all of them.
 *
 * The chat holds a WINDOW of the transcript: opening a session loads the
 * newest page, scrolling up loads more, and collapsed function-call runs arrive
 * as placeholders with no arguments or results (`unloaded`). An export from
 * that window would be a file with a hole at the top and empty calls in the
 * middle. When the window is partial — pages above it, a placeholder in it,
 * or a chat listed but not open (never hydrated, or stale since it left the
 * screen) — the whole active path is read again, without the pictures'
 * bytes: Markdown only names them. A window that already holds everything is
 * used as is. A failed read rejects: a file with a hole in it
 * looks complete to whoever opens it.
 */
export async function conversationForExport(
  conversation: Conversation,
): Promise<Conversation> {
  const partial =
    conversation.hydrated === false ||
    conversation.history?.hasMore === true ||
    conversation.messages.some(
      (m) => m.role === 'function-call' && m.unloaded === true,
    )
  if (!partial) return conversation
  const items = await fetchTranscript(conversation.id)
  return {
    ...conversation,
    messages: transcriptToMessages(items, conversation.id),
  }
}
