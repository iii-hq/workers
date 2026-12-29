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
  type ChatProject,
  getChatSettings,
  listProjects,
  PROJECTS_CREATE_FUNCTION_ID,
  projectOf,
} from '@/lib/backend/projects'
import { getChatCapabilities } from '@/lib/chat-capabilities'
import {
  type CreatedWorktree,
  parseGlobalWorktrees,
  WORKTREE_CREATE_FUNCTION_ID,
  WORKTREE_REMOVE_FUNCTION_ID,
  type WorktreeStart,
  worktreeNotice,
  worktreeStart,
} from '@/lib/chat-worktree'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { fetchNewChatWorkingDir } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

/** Outwaits the worker's own limits for a fetch and a checkout. */
const CREATE_TIMEOUT_MS = 660_000
/** The IDE worker's code for a folder it can make no worktree of. */
const NO_WORKTREE = 'S223'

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
const unused = new Map<string, { from: string; start: Promise<ChatStart> }>()

/** Handed back by `keepChatStart`, with the choices they were made for. */
const kept = new Map<string, { from: string; start: ChatStart }>()
const choicesOf = (chat: Pick<NewChat, 'workingDir' | 'projectId'>) =>
  JSON.stringify([chat.workingDir ?? null, chat.projectId ?? null])

/**
 * A start whose chat has no session after all: that chat's next try gets it,
 * as long as `chat` still has the same folder and project. For one of
 * `startChatsTogether`, which nobody else keeps.
 */
export function keepChatStart(
  chat: Pick<NewChat, 'id' | 'workingDir' | 'projectId'>,
  start: ChatStart,
): void {
  kept.set(chat.id, { from: choicesOf(chat), start })
}

/** The chat's session exists, so its worktree is taken. */
export function chatStarted(chatId: string): void {
  unused.delete(chatId)
  kept.delete(chatId)
}

/**
 * Where a new chat works, with its worktree made now if it gets one; null
 * for a chat that has started or keeps its folder. Called before the chat's
 * session exists, so that a failure leaves an unsent draft and the next try
 * makes a worktree again. A worktree already made for the chat, or still
 * being made after a Stop, is used.
 */
export async function startNewChat(chat: NewChat): Promise<ChatStart | null> {
  if (!chat.draft || chat.parentId || chat.keepFolder || chat.noProject)
    return null
  const back = kept.get(chat.id)
  if (back?.from === choicesOf(chat)) return back.start
  const how = await wanted(chat)
  if (!('from' in how)) return how
  const from = JSON.stringify([how.dir, how.projectId, how.from])
  const known = unused.get(chat.id)
  if (known?.from === from) return known.start
  const start = make(how, chat.id)
  unused.set(chat.id, { from, start })
  start.catch(() => {
    if (unused.get(chat.id)?.start === start) unused.delete(chat.id)
  })
  return start
}

/**
 * Several new chats on one question, each in a worktree of its own from the
 * same commit: all of them, or an error and none. That holds whatever the
 * setting for new chats says, because they would write into one folder
 * otherwise. The first one fetches, so its notice is for the person.
 */
export async function startChatsTogether(
  chat: Pick<NewChat, 'projectId' | 'workingDir'>,
  count: number,
): Promise<ChatStart[]> {
  const how = await wanted({ ...chat, id: '', draft: true }, true)
  if (!('from' in how))
    throw new Error('the harness is too old for chats in worktrees')
  const first = await own(how)
  const { commit } = first.worktree
  // Without it the others would start wherever the branch is by then.
  if (!commit)
    return takeBack([first], new Error('its worktree names no commit'))
  const others = await Promise.allSettled(
    Array.from({ length: count - 1 }, () =>
      own({ ...how, from: { commit, fromRemote: false } }),
    ),
  )
  const failed = others.find((other) => other.status === 'rejected')
  const made = [
    first,
    ...others.flatMap((o) => (o.status === 'fulfilled' ? o.value : [])),
  ]
  return failed ? takeBack(made, failed.reason) : made
}

type OwnStart = ChatStart & { worktree: CreatedWorktree }

async function own(how: Wanted): Promise<OwnStart> {
  const { worktree, ...start } = await make(how)
  if (!worktree)
    throw new Error(start.notice ?? 'this folder is in no git repository')
  return { ...start, worktree }
}

/** Nothing has run in them, so the IDE worker lets them go with their branch.
    Throws `why`, with those that stay: a worker may not be able to. */
async function takeBack(made: OwnStart[], why: unknown): Promise<never> {
  const stay: string[] = []
  const client = await getIiiClient()
  for (const { worktree } of made)
    await client
      .call(WORKTREE_REMOVE_FUNCTION_ID, { path: worktree.path })
      .catch(() => stay.push(worktree.path))
  if (stay.length === 0) throw why
  throw new Error(
    `${errText(why)}. Made already, and still there: ${stay.join(', ')}`,
  )
}

interface Wanted {
  dir: string
  /** The project `dir` is in, whose scripts run in the worktree. */
  project: ChatProject | null
  projectId?: string
  from: WorktreeStart
}

/** Read afresh for every start: what was read when the page opened knows
    nothing of a harness that came up later. */
async function wanted(
  chat: NewChat,
  /** Also where new chats get none. */
  always = false,
): Promise<Wanted | ChatStart> {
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
  const from = worktreeStart(
    always ? { ...settings, newChats: true } : settings,
    always ? { worktree: { mode: 'on' } } : project,
  )
  if (!from) return plain
  // Without this it would run wherever the harness was started.
  if (!dir) throw new Error('no folder is known yet. Pick one and send again')
  const projectId = chat.projectId ?? project?.id
  return {
    dir,
    project: project ?? null,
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
  { dir, project, projectId, from }: Wanted,
  /** Absent for several at once: none of them is on screen yet. */
  chatId?: string,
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
  if (chatId) making.add(chatId)
  changed()
  try {
    const made = await client.call<CreatedWorktree>(
      WORKTREE_CREATE_FUNCTION_ID,
      {
        path: dir,
        from_remote: from.fromRemote,
        ...(from.commit ? { base: from.commit } : {}),
      },
      { timeoutMs: CREATE_TIMEOUT_MS },
    )
    return {
      folder: made.folder,
      worktree: { ...made, origin: { dir, project } },
      ...(projectId ? { projectId } : {}),
      notice: worktreeNotice(made),
    }
  } catch (err) {
    if ((err as { code?: unknown } | null)?.code !== NO_WORKTREE) throw err
    const why = errText(err).replace(/^S\d+: /, '')
    // A plain folder never had a worktree to miss.
    return inFolder(why.includes('not in a git repository') ? undefined : why)
  } finally {
    if (chatId) making.delete(chatId)
    changed()
  }
}
