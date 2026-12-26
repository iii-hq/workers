// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { ATTACHMENTS_ONLY } from '@/lib/backend/harness-send'
import { isHandoffMessage } from '@/lib/chat-handoff'
import { promptText } from '@/lib/conversation-import'
import { parseCompactCommand } from '@/lib/slash-commands'
import type { Message } from '@/types/chat'
import type { SentPrompt } from '../host'

/** What the person sent in a chat, oldest first, the same words in a row once. */
export function sentPrompts(
  messages: readonly Message[],
  /** From another app, whose records have its own additions in them. */
  imported = false,
): SentPrompt[] {
  const prompts: SentPrompt[] = []
  for (const message of messages) {
    if (message.role !== 'user') continue
    // Schedules, observers, other chats and commands: nobody wrote these.
    const typed =
      !message.notification &&
      !message.reaction &&
      !message.spawn &&
      !message.validation &&
      !message.command
    const text = (
      imported ? promptText(message.content) : message.content
    ).trim()
    if (
      !typed ||
      !text ||
      text === ATTACHMENTS_ONLY ||
      parseCompactCommand(text) ||
      isHandoffMessage(text)
    )
      continue
    const prompt = {
      id: message.id,
      text,
      // A skill or a mentioned file has a chip too, but stands in the words.
      files: (message.attachments ?? []).filter(
        (file) => file.attachmentId || file.file || file.dataUrl,
      ).length,
    }
    if (prompts.at(-1)?.text === text) prompts.pop()
    prompts.push(prompt)
  }
  return prompts
}

/**
 * The prompt one step from `at` (null = the person's own, empty box); null
 * past the newest, which is the empty box again. Undefined: nowhere to go.
 */
export function stepPrompt(
  prompts: readonly SentPrompt[],
  at: SentPrompt | null,
  direction: 'up' | 'down',
): SentPrompt | null | undefined {
  if (at === null) return direction === 'up' ? prompts.at(-1) : undefined
  let index = prompts.findIndex((prompt) => prompt.id === at.id)
  // Its row got another id, as a sent one does once the harness has it.
  if (index < 0) index = prompts.map(({ text }) => text).lastIndexOf(at.text)
  if (index < 0) return undefined
  if (direction === 'up') return index > 0 ? prompts[index - 1] : undefined
  return prompts[index + 1] ?? null
}

export function filesLeftBehind(files: number): string | null {
  if (files === 0) return null
  return files === 1
    ? "1 file wasn't brought along."
    : `${files} files weren't brought along.`
}
