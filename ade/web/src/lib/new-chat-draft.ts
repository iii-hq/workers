import type { NewChatDraft } from '@/components/chat/NewChatDialog'
import { DEFAULT_SYSTEM_PROMPT_STATE } from '@/components/chat/system-prompt-selection'
import type { NewChatStart } from '@/components/projects/AskProject'
import { attachmentsFromFiles } from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { appendToDraft } from '@/lib/chat-aside'
import { isChatStarting } from '@/lib/chat-start'
import {
  attachToComposer,
  composerForSession,
  insertIntoComposer,
} from '@/lib/composer-insert'
import { loadLastThinkingLevel } from '@/lib/storage'
import {
  type Attachment,
  type Conversation,
  DEFAULT_THINKING_LEVEL,
} from '@/types/chat'

/** The chat, as long as nothing in it is sent or on its way: while it starts,
    its worktree is made of the project it had. */
export function unsentChat(
  chats: readonly Conversation[],
  id: string,
): Conversation | undefined {
  return chats.find(
    (chat) =>
      chat.id === id &&
      chat.draft === true &&
      !isChatStarting(id) &&
      !chat.messages.some((message) => message.role === 'user'),
  )
}

/** What was pasted while the list was open. */
export interface Pasted {
  text: string
  files: File[]
}

export const NOTHING_PASTED: Pasted = { text: '', files: [] }

export const hasPasted = ({ text, files }: Pasted) =>
  text !== '' || files.length > 0

export const pastedFrom = (data: DataTransfer): Pasted => ({
  text: data.getData('text/plain'),
  files: Array.from(data.files),
})

export const withPasted = (before: Pasted, more: Pasted): Pasted => ({
  text: [before.text, more.text].filter(Boolean).join('\n'),
  files: [...before.files, ...more.files],
})

/** Where a chat keeps what was written in it and not sent. */
export interface DraftStore {
  getDraftText: (id: string) => string | undefined
  setDraftText: (id: string, text: string) => void
  getDraftAttachments: (id: string) => Attachment[] | undefined
  setDraftAttachments: (id: string, attachments: Attachment[]) => void
}

/**
 * Put it into this chat's message: through its composer, or into its stored
 * draft while no composer of this chat is on screen.
 */
export async function addToDraft(
  chatId: string,
  { text, files }: Pasted,
  drafts: DraftStore,
  /** False while the caret belongs somewhere else. */
  focus = true,
): Promise<void> {
  const composerId = composerForSession(chatId)
  if (composerId !== null) {
    if (text) insertIntoComposer(text, { composerId, focus })
    attachToComposer(files, composerId)
    return
  }
  if (text)
    drafts.setDraftText(
      chatId,
      appendToDraft(drafts.getDraftText(chatId), text),
    )
  if (files.length === 0) return
  const added = await attachmentsFromFiles(files)
  // A composer that came up meanwhile reads the stored files only once.
  const late = composerForSession(chatId)
  if (late !== null) attachToComposer(files, late)
  else {
    const kept = drafts.getDraftAttachments(chatId) ?? []
    drafts.setDraftAttachments(chatId, [...kept, ...withOwnNames(added, kept)])
  }
}

/** A chat that starts as the last one did, with what was picked and pasted. */
export async function draftFromStart(
  start: NewChatStart,
): Promise<NewChatDraft> {
  return {
    text: start.text,
    model: null,
    thinkingLevel: loadLastThinkingLevel() ?? DEFAULT_THINKING_LEVEL,
    workingDir: start.workingDir ?? null,
    noProject: start.noProject,
    systemPrompt: DEFAULT_SYSTEM_PROMPT_STATE,
    attachments: withOwnNames(await attachmentsFromFiles(start.files)),
  }
}

/**
 * Watch for clicks from now on. The answer says whether the caret is still
 * free, so that it is never taken from what the person clicked meanwhile.
 */
export function watchCaret(): () => boolean {
  let clicked = false
  const note = () => {
    clicked = true
  }
  window.addEventListener('pointerdown', note, { capture: true, once: true })
  return () => {
    window.removeEventListener('pointerdown', note, { capture: true })
    const at = document.activeElement
    return !clicked && (at === null || at === document.body)
  }
}
