/**
 * "Turn into project" (T3 Code's name for it): the folder a chat without a
 * project works in becomes a project, where it is, and the other chats without
 * a project in that folder come along.
 */
import {
  type ChatProject,
  type createProject,
  describeProjectError,
  NO_PROJECT,
  normalizeFolder,
  PROJECT_COLORS,
  PROJECT_NAME_MAX,
  type ProjectColor,
  parseProjectError,
} from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'

export type FolderChat = Pick<
  Conversation,
  'id' | 'workingDir' | 'projectId' | 'parentId' | 'draft'
>

/** The title of a chat nobody has named yet. */
const UNTITLED = 'New chat'

/**
 * Whether "Turn into project" is there for a chat: it is in no project, and
 * works in a folder that can become one. `shared` is where every chat without
 * a folder works (`fetchSharedFolders`); while it isn't known (null), nothing
 * is offered.
 */
export function canTurnIntoProject(
  chat: FolderChat,
  shared: readonly string[] | null,
  projects: readonly Pick<ChatProject, 'id' | 'folders'>[],
): boolean {
  if (chat.draft || chat.parentId || !shared) return false
  if (projects.some((project) => project.id === chat.projectId)) return false
  const own = normalizeFolder(chat.workingDir ?? '')
  return isOwnFolder(own, shared) && !projectWithFolder(own, projects)
}

/** A folder that isn't everybody's: not the shared one, nor one around it. */
function isOwnFolder(folder: string, shared: readonly string[]): boolean {
  if (!folder || folder === '/') return false
  return !shared.some((each) => {
    const all = normalizeFolder(each)
    return all === folder || all.startsWith(`${folder}/`)
  })
}

/** The project that lists this very folder. */
function projectWithFolder<P extends Pick<ChatProject, 'folders'>>(
  folder: string,
  projects: readonly P[],
): P | undefined {
  return projects.find((project) =>
    project.folders.some((held) => normalizeFolder(held) === folder),
  )
}

/** `text` in at most `max` characters, as the harness counts them. */
function clip(text: string, max: number): string {
  return Array.from(text).slice(0, max).join('').trimEnd()
}

/**
 * The project's name: the chat's title, else the folder's name, with a number
 * when another project has it.
 */
export function projectNameFor(
  title: string,
  folder: string,
  projects: readonly Pick<ChatProject, 'name'>[],
): string {
  const words = title.replace(/\s+/g, ' ').trim()
  const last = normalizeFolder(folder).split('/').at(-1) ?? ''
  const wanted = words && words !== UNTITLED ? words : last || 'project'
  const taken = new Set(projects.map((project) => project.name.toLowerCase()))
  const first = clip(wanted, PROJECT_NAME_MAX)
  if (!taken.has(first.toLowerCase())) return first
  for (let number = 2; ; number++) {
    const end = `-${number}`
    const name = clip(wanted, PROJECT_NAME_MAX - end.length) + end
    if (!taken.has(name.toLowerCase())) return name
  }
}

/** The first colour no project has, else the one the fewest have. */
export function freeProjectColor(
  projects: readonly Pick<ChatProject, 'color'>[],
): ProjectColor {
  const uses = (color: ProjectColor) =>
    projects.filter((project) => project.color === color).length
  return PROJECT_COLORS.map(({ value }) => value).reduce((best, color) =>
    uses(color) < uses(best) ? color : best,
  )
}

/** A chat in no project: kept out on purpose, or simply not in one. */
function hasNoProject(chat: Pick<FolderChat, 'projectId'>): boolean {
  return !chat.projectId || chat.projectId === NO_PROJECT
}

/**
 * The chats that go with `chat`: it, and every other one without a project
 * that works in this very folder. The harness takes their sub-agents and side
 * chats along.
 */
export function chatsToBring(
  chat: FolderChat,
  chats: readonly FolderChat[],
  folder: string,
): string[] {
  const own = normalizeFolder(folder)
  const others = chats.filter(
    (other) =>
      !other.draft &&
      !other.parentId &&
      hasNoProject(other) &&
      normalizeFolder(other.workingDir ?? '') === own,
  )
  return [...new Set([chat.id, ...others.map((other) => other.id)])]
}

/** What `turnIntoProject` asks of the engine: how things are now. */
export interface TurnEngine {
  projects: () => Promise<readonly ChatProject[]>
  sharedFolders: () => Promise<readonly string[]>
  /** One chat, or null when it is gone. */
  chat: (id: string) => Promise<FolderChat | null>
  /** The chats in a folder, those the sidebar doesn't list included. */
  chatsIn: (folder: string) => Promise<readonly FolderChat[]>
  create: typeof createProject
  move: (chatIds: readonly string[], projectId: string) => Promise<unknown>
}

/**
 * Makes the project and puts the chats in it. It goes by what the engine says
 * at that moment, not by the list: another window may have moved a chat, and a
 * second try finishes what the first began. Its errors are sentences for the
 * screen.
 */
export async function turnIntoProject(
  chat: Pick<Conversation, 'id' | 'title'>,
  listed: readonly FolderChat[],
  engine: TurnEngine,
): Promise<void> {
  let folder = ''
  try {
    // All of this before the project is made: a failure here changes nothing.
    const [now, shared, projects] = await Promise.all([
      engine.chat(chat.id),
      engine.sharedFolders(),
      engine.projects(),
    ])
    if (!now) throw new Error('This chat is gone.')
    folder = normalizeFolder(now.workingDir ?? '')
    if (!isOwnFolder(folder, shared))
      throw new Error('This chat has no folder of its own any more.')
    const home = projects.find((project) => project.id === now.projectId)
    if (home && home.id !== projectWithFolder(folder, projects)?.id)
      throw new Error(`This chat is in “${home.name}” by now.`)
    const chats = [now, ...(await chatsOf(folder, listed, engine))]
    const projectId = await projectFor(chat.title, folder, engine)
    await engine.move(chatsToBring(now, chats, folder), projectId)
  } catch (error) {
    const { message } = describeProjectError(error, {
      name: chat.title,
      folders: [folder],
    })
    throw new Error(message, { cause: error })
  }
}

/**
 * The chats in `folder`: those the engine finds by it, and the listed ones it
 * can't find that way, each asked for once more.
 */
async function chatsOf(
  folder: string,
  listed: readonly FolderChat[],
  engine: TurnEngine,
): Promise<FolderChat[]> {
  const found = await engine.chatsIn(folder)
  const known = new Set(found.map((chat) => chat.id))
  const open = listed.filter(
    (chat) =>
      !chat.draft &&
      !known.has(chat.id) &&
      normalizeFolder(chat.workingDir ?? '') === folder,
  )
  const asked = await Promise.all(open.map((chat) => engine.chat(chat.id)))
  return [...found, ...asked.filter((chat) => chat !== null)]
}

/** The project that has the folder, made when there is none. */
async function projectFor(
  title: string,
  folder: string,
  engine: TurnEngine,
): Promise<string> {
  for (let again = false; ; again = true) {
    const projects = await engine.projects()
    const there = projectWithFolder(folder, projects)
    if (there) return there.id
    try {
      const made = await engine.create({
        name: projectNameFor(title, folder, projects),
        color: freeProjectColor(projects),
        folders: [folder],
        // It would bring the chats in the folders below as well.
        bring_existing: false,
      })
      return made.project.id
    } catch (error) {
      // Somebody made a project since the list was read: this folder's, or
      // another one with this name. The new list tells.
      const code = parseProjectError(error)?.code
      if (again || (code !== 'name_taken' && code !== 'folder_taken'))
        throw error
    }
  }
}
