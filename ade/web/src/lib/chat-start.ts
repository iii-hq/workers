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
import { tellGoing, tellGoingEnded } from '@/lib/going-chats'
import { getIiiClient } from '@/lib/iii-client'
import {
  noteAhead,
  takeBack,
  taken,
  WORKTREE_REMOVE_FUNCTION_ID,
} from '@/lib/unused-worktrees'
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
  tellGoing(chatId)
  changed()
  return {
    stopped,
    end: () => {
      starting.delete(chatId)
      tellGoingEnded(chatId)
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
  | 'pickedWorktree'
>

/** Worktrees made for a chat whose message then did not go out. */
interface Made {
  from: string
  start: Promise<ChatStart>
  /** The send that waits for it, by its Stop. */
  begun: (() => void) | undefined
  /** Made ahead of its message. */
  early?: boolean
  /** A send went on with it. */
  had?: boolean
}
const unused = new Map<string, Made>()

/** Made ahead, and no send has it: none took it yet, or that one was stopped. */
const isFree = (chatId: string, { early, had, begun }: Made): boolean =>
  Boolean(early && !had && (!begun || begun !== starting.get(chatId)))

/** Handed back by `keepChatStart`, with the choices they were made for. */
const kept = new Map<string, { from: string; start: ChatStart }>()
type Choices = Pick<NewChat, 'workingDir' | 'projectId' | 'pickedWorktree'>
const choicesOf = (chat: Choices) =>
  JSON.stringify([
    chat.workingDir ?? null,
    chat.projectId ?? null,
    chat.pickedWorktree ?? null,
  ])

/**
 * A start whose chat has no session after all: that chat's next try gets it,
 * as long as `chat` still has the same folder, project and worktree choice.
 * For one of `startChatsTogether`, which nobody else keeps.
 */
export function keepChatStart(
  chat: Pick<NewChat, 'id'> & Choices,
  start: ChatStart,
): void {
  kept.set(chat.id, { from: choicesOf(chat), start })
}

function keptStart(chat: NewChat): ChatStart | undefined {
  const back = kept.get(chat.id)
  return back?.from === choicesOf(chat) ? back.start : undefined
}

/** The chat's session exists, so its worktree is taken. */
export function chatStarted(chatId: string): void {
  unused.delete(chatId)
  kept.delete(chatId)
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
  if (!chat.draft || chat.parentId || chat.keepFolder || chat.noProject) {
    dropAhead(chat.id)
    return null
  }
  const back = keptStart(chat)
  if (back) {
    // While it was written, another one may have been made ahead.
    dropAhead(chat.id)
    return back
  }
  const begun = starting.get(chat.id)
  const how = await wanted(chat)
  if (!('from' in how)) {
    dropAhead(chat.id)
    return how
  }
  const from = keyOf(how)
  const known = unused.get(chat.id)
  if (known?.from === from) {
    // One that was stopped meanwhile takes nothing from the send after it.
    const sends = begun === starting.get(chat.id)
    if (sends) known.begun = begun
    if (!sends || !known.early) return known.start
    try {
      const start = await known.start
      // Stopped meanwhile, it waits for the next message.
      if (begun === starting.get(chat.id)) {
        known.had = true
        if (start.worktree) taken(start.worktree.path)
      }
      // The project as it is now: its scripts can have changed since.
      const origin = { dir: how.dir, project: how.project }
      return start.worktree
        ? { ...start, worktree: { ...start.worktree, origin } }
        : start
    } catch {
      // Nobody saw it fail. Made again, the chat says what is wrong.
      if (begun !== starting.get(chat.id)) throw new Error('it was stopped')
      return startNewChat(chat)
    }
  }
  dropAhead(chat.id)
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
  const how = await wanted({
    id: '',
    draft: true,
    projectId: chat.projectId,
    workingDir: chat.workingDir,
    pickedWorktree: true,
  })
  if (!('from' in how))
    throw new Error('the harness is too old for chats in worktrees')
  const first = await own(how)
  const { commit } = first.worktree
  // Without it the others would start wherever the branch is by then.
  if (!commit)
    return takeAllBack([first], new Error('its worktree names no commit'))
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
  return failed ? takeAllBack(made, failed.reason) : made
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
async function takeAllBack(made: OwnStart[], why: unknown): Promise<never> {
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

/**
 * Makes the worktree this chat gets, if it gets one, before its message is
 * sent: `startNewChat` then finds it. Answers its folder, or null when there is
 * none to make. Only where the IDE worker can take one back that nobody used.
 */
export async function startAhead(
  chat: NewChat,
  /** Still so once it is known what to make. */
  wantedStill: () => boolean,
): Promise<string | null> {
  if (!chat.draft || chat.parentId || chat.keepFolder || chat.noProject)
    return null
  // Made already, in a try that did not go out.
  if (keptStart(chat)) return null
  const how = await wanted(chat)
  if (!('from' in how)) return null
  const from = keyOf(how)
  // Made ahead of a message that was stopped: it waits for this one now.
  const there = unused.get(chat.id)
  if (there?.from === from && wantedStill()) {
    const path = (await there.start).worktree?.path
    if (!path || unused.get(chat.id) !== there || !isFree(chat.id, there))
      return null
    noteAhead(path)
    return path
  }
  const ide = await functions('shell::')
  if (!ide.has(WORKTREE_CREATE_FUNCTION_ID)) return null
  if (!ide.has(WORKTREE_REMOVE_FUNCTION_ID)) return null
  // A send came first, or the message is gone.
  if (starting.has(chat.id) || unused.has(chat.id) || !wantedStill())
    return null
  const start = makeAhead(how)
  const made: Made = { from, begun: undefined, early: true, start }
  unused.set(chat.id, made)
  try {
    return (await start).worktree?.path ?? null
  } catch (error) {
    if (unused.get(chat.id) === made) unused.delete(chat.id)
    throw error
  }
}

/** Whether a worktree is there, or on its way, for this chat's next try. */
export function hasUnused(chatId: string): boolean {
  return unused.has(chatId)
}

/** Takes the worktree back that was made ahead for this chat, unless its
    message took it. */
export function dropAhead(chatId: string): void {
  const made = unused.get(chatId)
  if (!made || !isFree(chatId, made)) return
  unused.delete(chatId)
  void made.start
    .then(({ worktree }) => worktree && takeBack(worktree.path))
    .catch(() => {})
}

async function makeAhead({ dir, projectId, from }: Wanted): Promise<ChatStart> {
  const client = await getIiiClient()
  const made = await client.call<CreatedWorktree>(
    WORKTREE_CREATE_FUNCTION_ID,
    { path: dir, from_remote: from.fromRemote },
    { timeoutMs: CREATE_TIMEOUT_MS },
  )
  noteAhead(made.path)
  return {
    folder: made.folder,
    worktree: made,
    ...(projectId ? { projectId } : {}),
    notice: worktreeNotice(made),
  }
}

const keyOf = (how: Wanted) =>
  JSON.stringify([how.dir, how.projectId, how.from])

interface Wanted {
  dir: string
  /** The project `dir` is in, whose scripts run in the worktree. */
  project: ChatProject | null
  projectId?: string
  from: WorktreeStart
}

const inFolderItself = (why: string) =>
  `this chat works in the folder itself, without a worktree: ${why}.`

/** Read afresh for every start: what was read when the page opened knows
    nothing of a harness that came up later. */
async function wanted(chat: NewChat): Promise<Wanted | ChatStart> {
  const harness = await functions('harness::')
  if (harness.size === 0) throw new Error('the harness is not there. Try again')
  const dir = chat.workingDir ?? (await fetchNewChatWorkingDir())
  const plain: ChatStart = { folder: dir, worktree: null }
  // Picked for this chat while the harness still had the setting.
  const tooOld = () =>
    chat.pickedWorktree
      ? { ...plain, notice: inFolderItself('the harness is too old for one') }
      : plain
  if (!harness.has(CHAT_SETTINGS_GET_FUNCTION_ID)) {
    // It was there when the page last looked: a harness that is coming up.
    if (getChatCapabilities().chatSettings)
      throw new Error('the harness is still starting. Try again')
    return tooOld()
  }
  const settings = parseGlobalWorktrees(await getChatSettings())
  if (!settings) return tooOld()
  const list = harness.has(PROJECTS_CREATE_FUNCTION_ID)
    ? await listProjects()
    : { projects: [] }
  const project = chat.projectId
    ? list.projects.find((p) => p.id === chat.projectId)
    : projectOf(dir, list.projects)
  const from = worktreeStart(settings, project, chat.pickedWorktree)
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
  /** Absent, as is the rest, for several at once: none of them is on screen
      yet to show the steps, and each is taken back by who asked for it. */
  chatId?: string,
  /** What it is made from, in one word. */
  key = '',
  /** Whether anybody still waits for it. */
  stillWanted: () => boolean = () => true,
): Promise<ChatStart> {
  const inFolder = (why?: string): ChatStart => ({
    folder: dir,
    worktree: null,
    ...(why
      ? {
          notice: inFolderItself(why),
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
  if (chatId) making.add(chatId)
  changed()
  try {
    const request = {
      path: dir,
      from_remote: from.fromRemote,
      ...(from.commit ? { base: from.commit } : {}),
    }
    const made =
      chatId && ide.has(SETUP_GET_FUNCTION_ID)
        ? await followedWorktree(chatId, request, key)
        : await client.call<CreatedWorktree>(
            WORKTREE_CREATE_FUNCTION_ID,
            request,
            { timeoutMs: CREATE_TIMEOUT_MS },
          )
    if (made === 'local') return inFolder()
    return {
      folder: made.folder,
      worktree: { ...made, origin: { dir, project } },
      ...(projectId ? { projectId } : {}),
      notice: worktreeNotice(made),
    }
  } catch (err) {
    if ((err as { code?: unknown } | null)?.code !== NO_WORKTREE) throw err
    // Also for a folder in no git repository, and when only a setting asked for
    // one: whoever expects a folder of its own has to see that it is shared.
    return inFolder(errText(err).replace(/^S\d+: /, ''))
  } finally {
    if (chatId) making.delete(chatId)
    changed()
  }
}
