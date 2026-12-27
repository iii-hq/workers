/**
 * The start of a new chat: from its first send until its session exists. If
 * the chat gets a git worktree, that takes as long as a fetch and a checkout.
 *
 * The state is the chat's, not the open view's: while a chat starts, no view
 * sends it again, "New chat" does not hand it out, and Stop can end the wait
 * from wherever it is opened.
 */

import {
  CHAT_SETTINGS_GET_FUNCTION_ID,
  getChatSettings,
  listProjects,
  PROJECTS_CREATE_FUNCTION_ID,
  projectOf,
} from '@/lib/backend/projects'
import { getChatCapabilities } from '@/lib/chat-capabilities'
import {
  CREATE_TIMEOUT_MS,
  chooseSetup,
  endSetup,
  followedWorktree,
  forgetSetup,
  NO_WORKTREE,
  SETUP_GET_FUNCTION_ID,
  spendResume,
} from '@/lib/chat-folder-setup'
import {
  type CreatedWorktree,
  parseGlobalWorktrees,
  WORKTREE_CREATE_FUNCTION_ID,
  type WorktreeStart,
  worktreeNotice,
  worktreeStart,
} from '@/lib/chat-worktree'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { fetchNewChatWorkingDir } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

/* ── which chats are starting ───────────────────────────────────────── */

const starting = new Map<string, () => void>()
const listeners = new Set<() => void>()
const changed = () => {
  for (const listener of listeners) listener()
}

export function onChatStarts(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function isChatStarting(chatId: string): boolean {
  return starting.has(chatId)
}

/** End the wait of a chat that starts. False when none does. */
export function stopChatStart(chatId: string): boolean {
  const stop = starting.get(chatId)
  stop?.()
  // One that is followed is taken back; the next try makes another.
  if (chooseSetup(chatId, 'stop')) unused.delete(chatId)
  return stop !== undefined
}

/**
 * Mark the chat as starting. `stopped` resolves when somebody stops it;
 * `end` takes the mark away. Null when the chat starts already.
 */
export function beginChatStart(
  chatId: string,
): { stopped: Promise<'stopped'>; end: () => void } | null {
  if (starting.has(chatId)) return null
  spendResume(chatId)
  let stop = () => {}
  const stopped = new Promise<'stopped'>((resolve) => {
    stop = () => resolve('stopped')
  })
  starting.set(chatId, stop)
  changed()
  return {
    stopped,
    end: () => {
      starting.delete(chatId)
      endSetup(chatId)
      changed()
    },
  }
}

/** Chats whose worktree the IDE worker makes right now. */
const making = new Set<string>()

export function isMakingWorktree(chatId: string): boolean {
  return making.has(chatId)
}

/* ── where a new chat works ─────────────────────────────────────────── */

export interface ChatStart {
  /** Where it works; null for a chat without a folder. */
  folder: string | null
  /** Its own worktree; null when it works in the folder it was given. */
  worktree: CreatedWorktree | null
  /** The project it belongs to: a worktree lies outside the project's folder. */
  projectId?: string
  /** What the person should read before the agent begins. */
  notice?: string
}

type NewChat = Pick<
  Conversation,
  | 'id'
  | 'draft'
  | 'parentId'
  | 'projectId'
  | 'workingDir'
  | 'keepFolder'
  | 'noProject'
>

/** Worktrees made for a chat whose message then did not go out. */
interface Made {
  from: string
  start: Promise<ChatStart>
  /** The send that waits for it, by its Stop. */
  begun: (() => void) | undefined
}
const unused = new Map<string, Made>()

/** The chat's session exists, so its worktree is taken. */
export function chatStarted(chatId: string): void {
  unused.delete(chatId)
  forgetSetup(chatId)
}

/**
 * Where a new chat works, with its worktree made now if it gets one; null
 * for a chat that has started or keeps its folder. Called before the chat's
 * session exists, so that a failure leaves an unsent draft and the next try
 * makes a worktree again. A worktree already made for the chat is used, and
 * so is one that an older worker still makes after a Stop; a newer one takes
 * it back then.
 */
export async function startNewChat(chat: NewChat): Promise<ChatStart | null> {
  if (!chat.draft || chat.parentId || chat.keepFolder || chat.noProject)
    return null
  const begun = starting.get(chat.id)
  const how = await wanted(chat)
  if (!('from' in how)) return how
  const from = JSON.stringify([how.dir, how.projectId, how.from])
  const known = unused.get(chat.id)
  if (known?.from === from) {
    // One that was stopped meanwhile takes nothing from the send after it.
    if (begun === starting.get(chat.id)) known.begun = begun
    return known.start
  }
  // Not when it was stopped or deleted, or sent again from another folder.
  const stillWanted = () => made.begun === starting.get(chat.id)
  const made: Made = {
    from,
    begun,
    start: make(how, chat.id, from, stillWanted),
  }
  const { start } = made
  unused.set(chat.id, made)
  start.catch(() => {
    if (unused.get(chat.id)?.start === start) unused.delete(chat.id)
  })
  return start
}

interface Wanted {
  dir: string
  projectId?: string
  from: WorktreeStart
}

/** Read afresh for every start: what was read when the page opened knows
    nothing of a harness that came up later. */
async function wanted(chat: NewChat): Promise<Wanted | ChatStart> {
  const harness = await functions('harness::')
  if (harness.size === 0) throw new Error('the harness is not there. Try again')
  const dir = chat.workingDir ?? (await fetchNewChatWorkingDir())
  const plain: ChatStart = { folder: dir, worktree: null }
  if (!harness.has(CHAT_SETTINGS_GET_FUNCTION_ID)) {
    // It was there when the page last looked: a harness that is coming up.
    if (getChatCapabilities().chatSettings)
      throw new Error('the harness is still starting. Try again')
    return plain
  }
  const settings = parseGlobalWorktrees(await getChatSettings())
  if (!settings) return plain
  const list = harness.has(PROJECTS_CREATE_FUNCTION_ID)
    ? await listProjects()
    : { projects: [] }
  const project = chat.projectId
    ? list.projects.find((p) => p.id === chat.projectId)
    : projectOf(dir, list.projects)
  const from = worktreeStart(settings, project)
  if (!from) return plain
  // Without this it would run wherever the harness was started.
  if (!dir) throw new Error('no folder is known yet. Pick one and send again')
  const projectId = chat.projectId ?? project?.id
  return {
    dir,
    from,
    ...(projectId ? { projectId } : {}),
  }
}

/** The registered functions under `prefix`; none when the worker is not there. */
async function functions(prefix: string): Promise<Set<unknown>> {
  const client = await getIiiClient()
  const answer = await client.call<{ functions?: { function_id?: unknown }[] }>(
    'engine::functions::list',
    { prefix, include_internal: true },
  )
  return new Set((answer?.functions ?? []).map((f) => f.function_id))
}

/** Make the worktree. Only "none can be made here" is an answer; any other
    failure throws, so that nothing runs in the person's own checkout. */
async function make(
  { dir, projectId, from }: Wanted,
  chatId: string,
  /** What it is made from, in one word. */
  key: string,
  /** Whether anybody still waits for it. */
  stillWanted: () => boolean,
): Promise<ChatStart> {
  const inFolder = (why?: string): ChatStart => ({
    folder: dir,
    worktree: null,
    ...(why
      ? {
          notice: `this chat works in the folder itself, without a worktree: ${why}.`,
        }
      : {}),
  })
  const ide = await functions('shell::')
  if (ide.size === 0) throw new Error('the IDE worker is not there. Try again')
  if (!ide.has(WORKTREE_CREATE_FUNCTION_ID))
    return inFolder('the IDE worker is too old to make one')
  const client = await getIiiClient()
  // With an older worker it is made, and the next try uses it.
  if (ide.has(SETUP_GET_FUNCTION_ID) && !stillWanted())
    throw new Error('it was stopped')
  making.add(chatId)
  changed()
  try {
    const request = { path: dir, from_remote: from.fromRemote }
    const made = ide.has(SETUP_GET_FUNCTION_ID)
      ? await followedWorktree(chatId, request, key)
      : await client.call<CreatedWorktree>(
          WORKTREE_CREATE_FUNCTION_ID,
          request,
          { timeoutMs: CREATE_TIMEOUT_MS },
        )
    if (made === 'local') return inFolder()
    return {
      folder: made.folder,
      worktree: made,
      ...(projectId ? { projectId } : {}),
      notice: worktreeNotice(made),
    }
  } catch (err) {
    if ((err as { code?: unknown } | null)?.code !== NO_WORKTREE) throw err
    const why = errText(err).replace(/^S\d+: /, '')
    // A plain folder never had a worktree to miss.
    return inFolder(why.includes('not in a git repository') ? undefined : why)
  } finally {
    making.delete(chatId)
    changed()
  }
}
