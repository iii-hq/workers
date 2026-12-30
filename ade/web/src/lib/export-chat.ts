/** One chat, out of the ADE: on the clipboard or in a Markdown file. */

import { copyTextToClipboard } from '@/lib/clipboard'
import { loadExportRedactor } from '@/lib/export-redaction'
import {
  buildExportFilename,
  conversationForExport,
  conversationToMarkdown,
  startMarkdownDownload,
} from '@/lib/export-session'
import type { Conversation } from '@/types/chat'

export async function chatMarkdown(
  conversation: Conversation,
): Promise<string> {
  const redact = await loadExportRedactor()
  const whole = await conversationForExport(conversation)
  return conversationToMarkdown({ ...whole, messages: redact(whole.messages) })
}

export async function downloadChat(conversation: Conversation): Promise<void> {
  startMarkdownDownload(
    await chatMarkdown(conversation),
    buildExportFilename(conversation),
  )
}

/**
 * Copy the whole chat. A browser lets a page write to the clipboard only
 * right after a click, and a long chat takes longer than that to read, so
 * the write starts now and is handed the text as a promise.
 */
export async function copyChat(conversation: Conversation): Promise<void> {
  const markdown = chatMarkdown(conversation)
  if (navigator.clipboard?.write && typeof ClipboardItem !== 'undefined') {
    try {
      await navigator.clipboard.write([
        new ClipboardItem({
          'text/plain': markdown.then(
            (text) => new Blob([text], { type: 'text/plain' }),
          ),
        }),
      ])
      return
    } catch {
      // No promises in this browser's clipboard, or the read itself failed,
      // which the line below throws again.
    }
  }
  if (!(await copyTextToClipboard(await markdown))) {
    throw new Error('The browser did not allow copying. Try again.')
  }
}
