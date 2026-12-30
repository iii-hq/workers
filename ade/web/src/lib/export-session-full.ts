/**
 * "With sub-agents" export: bundles the chat plus every descendant sub-agent
 * session (linked via `metadata.parent_session_id`) into one Markdown file.
 * A sub-agent whose transcript cannot be read is marked in the file and
 * named to the caller; the chat itself, or the list, fails the export.
 */

import { loadExportRedactor } from '@/lib/export-redaction'
import { fetchTranscript, listEverySession } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Conversation, Message } from '@/types/chat'
import {
  buildExportFilename,
  conversationForExport,
  conversationToMarkdown,
  formatTimestamp,
  messagesToMarkdown,
  startMarkdownDownload,
} from './export-session'

/** Bound on each page of a sub-agent's transcript. */
const TRANSCRIPT_TIMEOUT_MS = 30_000

export interface DescendantSession {
  meta: SessionMeta
  depth: number
}

/**
 * Descendants of `rootId`, depth-first, siblings by `created_at` ascending;
 * root's direct children have depth 1. Cycle-safe via a visited set.
 */
export function collectDescendants(
  sessions: SessionMeta[],
  rootId: string,
): DescendantSession[] {
  const children = new Map<string, SessionMeta[]>()
  for (const s of sessions) {
    const parent = s.metadata?.parent_session_id
    if (typeof parent !== 'string' || parent === '') continue
    const list = children.get(parent)
    if (list) list.push(s)
    else children.set(parent, [s])
  }
  for (const list of children.values()) {
    list.sort((a, b) => a.created_at - b.created_at)
  }
  const out: DescendantSession[] = []
  const visited = new Set<string>([rootId])
  const walk = (id: string, depth: number) => {
    for (const child of children.get(id) ?? []) {
      if (visited.has(child.session_id)) continue
      visited.add(child.session_id)
      out.push({ meta: child, depth })
      walk(child.session_id, depth + 1)
    }
  }
  walk(rootId, 1)
  return out
}

/** One `# Sub-agent:` section; `null` messages = transcript fetch failed. */
export function subagentSectionToMarkdown(
  sub: DescendantSession,
  messages: Message[] | null,
): string {
  const { meta } = sub
  const parent = meta.metadata?.parent_session_id
  const header: string[] = [
    `# Sub-agent: ${meta.title || meta.session_id}`,
    '',
    `- ID: \`${meta.session_id}\``,
    `- Parent: \`${typeof parent === 'string' ? parent : 'unknown'}\``,
    `- Depth: ${sub.depth}`,
    `- Created: ${formatTimestamp(meta.created_at)}`,
    `- Updated: ${formatTimestamp(meta.updated_at)}`,
  ]
  if (messages === null) {
    return [...header, '', '---', '', '_(transcript unavailable)_'].join('\n')
  }
  header.push(`- Message count: ${messages.length}`)
  const body =
    messages.length === 0 ? '_(no messages)_' : messagesToMarkdown(messages)
  return [...header, '', '---', '', body].join('\n')
}

/**
 * Everything but the DOM, so tests can cover the assembly without a browser
 * click. `missing` names the sub-agents whose transcript could not be read.
 */
export async function assembleFullExport(
  windowed: Conversation,
): Promise<{ markdown: string; filename: string; missing: string[] }> {
  const redact = await loadExportRedactor()
  // The root section renders the conversation record, which the chat keeps
  // as a paged window; the export wants the whole transcript.
  const [whole, sessions] = await Promise.all([
    conversationForExport(windowed),
    listEverySession(),
  ])
  const descendants = collectDescendants(sessions, whole.id)
  const missing: string[] = []
  const sections: string[] = []
  for (const sub of descendants) {
    let messages: Message[] | null = null
    try {
      const items = await fetchTranscript(sub.meta.session_id, {
        timeoutMs: TRANSCRIPT_TIMEOUT_MS,
      })
      messages = redact(transcriptToMessages(items, sub.meta.session_id))
    } catch {
      missing.push(sub.meta.title || sub.meta.session_id)
    }
    sections.push(subagentSectionToMarkdown(sub, messages))
  }
  const main = conversationToMarkdown(
    { ...whole, messages: redact(whole.messages) },
    descendants.length,
  )
  const markdown = `${[main.trimEnd(), ...sections.map((s) => s.trimEnd())].join('\n\n')}\n`
  return { markdown, filename: buildExportFilename(whole, 'full'), missing }
}

/** "Download with sub-agents"; answers with the sub-agents left out. */
export async function downloadChatWithSubagents(
  conversation: Conversation,
): Promise<string[]> {
  const { markdown, filename, missing } = await assembleFullExport(conversation)
  startMarkdownDownload(markdown, filename)
  return missing
}
