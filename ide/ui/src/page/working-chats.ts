/* Which chats are at work in a checkout, all of them, not only the one
   beside the page: a switch, a rebase or a merge changes the files under
   an agent that is writing there. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { workspaceValidate } from './coder'
import { basename } from './paths'
import { isInside, readWorktrees, type Worktree, worktreeAt } from './worktrees'

interface WorkingChat {
  id: string
  /** The chat it works for: a sub-agent's, a side chat's. */
  parent?: string
  title: string
  folder: string
}

interface ChatPage {
  sessions: {
    session_id: string
    title?: string
    metadata?: { fs_scope?: { root?: string }; parent_session_id?: string; side_chat_of?: string }
  }[]
  next_cursor?: string
}

const PAGE_SIZE = 200
const TIMEOUT_MS = 15_000

const isMissing = (error: unknown) =>
  /function_not_found|function not found/i.test(
    `${(error as { code?: unknown } | null)?.code ?? ''} ${error instanceof Error ? error.message : ''}`,
  )

/** The worker looked and found no folder there: gone, not readable, or a file.
    Anything else, such as a timeout, says nothing about where it leads. */
const isNoFolder = (error: unknown) =>
  /\bS21[12]\b/.test(`${(error as { code?: unknown } | null)?.code ?? ''} ${errorMessage(error)}`)

/** Where the folder of `chat` really is. One that is no longer there counts by
    its name. */
async function realFolder(host: Host, { title, folder }: WorkingChat): Promise<string> {
  try {
    return (await workspaceValidate(host, folder)).path
  } catch (error: unknown) {
    if (isNoFolder(error)) return folder
    throw new Error(`could not see where “${title}” is working (${folder}): ${errorMessage(error)}`)
  }
}

/** Every chat that is working and has a folder. None where no chats are kept;
    any other failure throws, since half a list would name nobody. */
async function workingChats(host: Host): Promise<WorkingChat[]> {
  const chats: WorkingChat[] = []
  const seen = new Set<string>()
  let cursor: string | undefined
  do {
    let page: ChatPage
    try {
      page = await host.iii.call<ChatPage>(
        'session::list',
        { status: 'working', limit: PAGE_SIZE, ...(cursor === undefined ? {} : { cursor }) },
        { timeoutMs: TIMEOUT_MS },
      )
    } catch (error: unknown) {
      if (isMissing(error)) return []
      throw error
    }
    for (const { session_id: id, title, metadata } of page.sessions) {
      const folder = metadata?.fs_scope?.root
      if (!folder) continue
      const parent = metadata?.parent_session_id ?? metadata?.side_chat_of
      chats.push({ id, parent, title: title?.trim() || 'a chat without a title', folder })
    }
    cursor = page.next_cursor
    // One that comes back would ask for ever.
    if (cursor !== undefined && seen.has(cursor)) break
    if (cursor !== undefined) seen.add(cursor)
  } while (cursor !== undefined)
  return chats
}

/** Why `target` can't be changed right now, for the person: the chats at work
    in it. Null when there are none. A chat in a worktree below it is in that
    one, and a folder behind a link counts as where the link leads. */
export async function workingIn(host: Host, target: Pick<Worktree, 'path'>): Promise<string | null> {
  const chats = await workingChats(host)
  const real = new Map<string, string>()
  await Promise.all(
    [...new Map(chats.map((chat) => [chat.folder, chat])).values()].map(async (chat) => {
      real.set(chat.folder, await realFolder(host, chat))
    }),
  )
  const folderOf = (chat: WorkingChat) => real.get(chat.folder) ?? chat.folder
  const near = chats.filter((chat) => isInside(folderOf(chat), target.path))
  if (near.length === 0) return null
  // Read now: an agent can have made a worktree below this one since the page
  // listed them.
  const worktrees = await readWorktrees(host, target.path)
  const inside = near.filter((chat) => worktreeAt(worktrees, folderOf(chat))?.path === target.path)
  // The person knows the chat, not the sub-agent it has at work.
  const ids = new Set(inside.map((chat) => chat.id))
  const titles = inside
    .filter((chat) => chat.parent === undefined || !ids.has(chat.parent))
    .map((chat) => `“${chat.title}”${chat.parent === undefined ? '' : ' (of another chat)'}`)
  if (titles.length === 0) return null
  const who =
    titles.length > 2
      ? `${titles[0]} and ${titles.length - 1} more chats are`
      : `${titles.join(' and ')} ${titles.length === 1 ? 'is' : 'are'}`
  return `${who} working in ${basename(target.path)}: try again when that is done, or stop it`
}

/** Refuses a git that rewrites the files of the checkout `root` is in while
    a chat works there. */
export async function refuseUnderAgents(host: Host, root: string): Promise<void> {
  const here = worktreeAt(await readWorktrees(host, root), root)
  const why = here === null ? null : await workingIn(host, here)
  if (why !== null) throw new Error(why)
}
