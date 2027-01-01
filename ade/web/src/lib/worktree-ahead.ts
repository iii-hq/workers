/**
 * The worktree of a new chat, made while its first message is written: a fetch
 * and a checkout can take longer than the message does.
 *
 * It begins a moment after the first letter, for the folder and the project the
 * chat has then. The message takes it (`startNewChat`). When another folder is
 * picked, the chat is deleted or nothing is written for a while, it is taken back.
 */
import {
  dropAhead,
  hasUnused,
  isChatStarting,
  startAhead,
} from '@/lib/chat-start'
import { noteAhead, takeBackLeftOvers, WAITS_MS } from '@/lib/unused-worktrees'
import type { Conversation } from '@/types/chat'

/** Before that, most of what is typed is a word somebody deletes again. */
export const BEGINS_MS = 2_000

interface Ahead {
  /** What it is made for. */
  of: string
  begins: ReturnType<typeof setTimeout>
  ends: ReturnType<typeof setTimeout>
  path: string | null
  notedAt: number
}

const all = new Map<string, Ahead>()
let looked = false

/** The first message of `chat` is being written. */
export function writing(chat: Conversation, text: string): void {
  if (!chat.draft || chat.parentId || !text.trim()) return
  // Its first message is out already: this is the next one.
  if (isChatStarting(chat.id)) return
  keep(chat)
}

/** Its message was stopped and is in the box again. What was made for it waits
    as long as for one that is being written. */
export function waitsAgain(chat: Conversation): void {
  if (chat.draft && hasUnused(chat.id)) keep(chat)
}

function keep(chat: Conversation): void {
  const of = JSON.stringify([
    chat.workingDir,
    chat.projectId,
    chat.keepFolder,
    chat.noProject,
    chat.pickedWorktree,
  ])
  if (all.has(chat.id) && all.get(chat.id)?.of !== of) notSent(chat.id)
  const one = all.get(chat.id) ?? begin(chat, of)
  clearTimeout(one.ends)
  one.ends = setTimeout(() => notSent(chat.id), WAITS_MS)
  if (one.path && Date.now() - one.notedAt > WAITS_MS / 10) {
    one.notedAt = Date.now()
    noteAhead(one.path)
  }
}

function begin(chat: Conversation, of: string): Ahead {
  const one: Ahead = {
    of,
    begins: setTimeout(async () => {
      if (!looked) {
        looked = true
        void takeBackLeftOvers()
      }
      const still = () => all.get(chat.id) === one
      // What fails here is said when the message is sent and it is tried again.
      const path = await startAhead(chat, still).catch(() => null)
      one.notedAt = Date.now()
      one.path = path
    }, BEGINS_MS),
    ends: setTimeout(() => {}, 0),
    path: null,
    notedAt: 0,
  }
  all.set(chat.id, one)
  return one
}

/** Its message goes out, and takes what is there. */
export function messageGoesOut(chatId: string): void {
  const one = all.get(chatId)
  if (!one) return
  clearTimeout(one.begins)
  clearTimeout(one.ends)
  all.delete(chatId)
}

/** Its message is not sent, or not from this folder. */
export function notSent(chatId: string): void {
  messageGoesOut(chatId)
  dropAhead(chatId)
}
