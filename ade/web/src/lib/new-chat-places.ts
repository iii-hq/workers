import type { SavedFolder } from '@/lib/backend/folders'
import {
  type ChatProject,
  NO_PROJECT,
  normalizeFolder,
  type ProjectColor,
  projectOf,
  tildePath,
} from '@/lib/backend/projects'
import {
  type ChoiceGroup,
  searchChoiceGroups,
} from '@/lib/project-choice-search'
import { projectOfChat } from '@/lib/project-clones'
import type { Conversation } from '@/types/chat'

/** Where a new chat can start: a project, a folder of no project, or neither. */
export interface NewChatPlace {
  /** `project:<id>`, `folder:<path>` or `none`. */
  id: string
  kind: 'project' | 'folder' | 'none'
  name: string
  projectId?: string
  color?: ProjectColor
  /** The folders it can start in, the one to use first. Empty for `none`. */
  folders: readonly string[]
  lastUsedAt: number
  searchTerms: readonly string[]
  /** What taking it means, before its path: two rows can name one project. */
  verb?: string
}

/** The folder a chat goes on in, as a row beside its project's own. */
const KEPT_ID = 'own'

export const NO_PROJECT_PLACE: NewChatPlace = {
  id: 'none',
  kind: 'none',
  name: 'No project',
  folders: [],
  lastUsedAt: 0,
  searchTerms: ['No project'],
}

const recentFirst = (a: NewChatPlace, b: NewChatPlace) =>
  b.lastUsedAt - a.lastUsedAt

/** The folder a new chat in this project starts in: the one used last there. */
export function projectStartFolder(
  project: ChatProject,
  projects: readonly ChatProject[],
  recentFolders: readonly string[],
): string | undefined {
  return (
    recentFolders.find(
      (path) => projectOf(path, projects)?.id === project.id,
    ) ?? project.folders[0]
  )
}

/** Projects, then folders that belong to none, each with the last used first. */
export function newChatPlaces(
  projects: readonly ChatProject[],
  savedFolders: readonly SavedFolder[],
  isArchived: (groupKey: string) => boolean = () => false,
): NewChatPlace[] {
  const recent = [...savedFolders].sort(
    (a, b) => b.last_used_at - a.last_used_at,
  )
  const used = new Map<string, SavedFolder[]>()
  const loose: NewChatPlace[] = []
  for (const saved of recent) {
    const owner = projectOf(saved.path, projects)
    if (owner) {
      const list = used.get(owner.id)
      if (list) list.push(saved)
      else used.set(owner.id, [saved])
    } else if (!isArchived(`project:${normalizeFolder(saved.path)}`)) {
      loose.push({
        id: `folder:${saved.path}`,
        kind: 'folder',
        name: saved.name,
        folders: [saved.path],
        lastUsedAt: saved.last_used_at,
        searchTerms: [saved.name, tildePath(saved.path)],
      })
    }
  }
  const owned = projects
    .filter((p) => p.folders.length > 0 && !isArchived(`chat-project:${p.id}`))
    .map((project): NewChatPlace => {
      const last = used.get(project.id)?.[0]
      return {
        id: `project:${project.id}`,
        kind: 'project',
        name: project.name,
        projectId: project.id,
        color: project.color,
        folders: [
          ...new Set([...(last ? [last.path] : []), ...project.folders]),
        ],
        lastUsedAt: last?.last_used_at ?? 0,
        searchTerms: [project.name, ...project.folders.map(tildePath)],
      }
    })
    .sort(recentFirst)
  return [...owned, ...loose]
}

/** Where this chat is now; null while it has no folder and nothing was said. */
export function currentPlace(
  chat: Pick<
    Conversation,
    'workingDir' | 'keepFolder' | 'projectId' | 'noProject'
  >,
  projects: readonly ChatProject[],
  savedFolders: readonly SavedFolder[],
): NewChatPlace | null {
  if (chat.noProject) return NO_PROJECT_PLACE
  const place = placeOf(chat, projects, savedFolders)
  // A row of its own: the same project below it is a fresh start there.
  return place && chat.keepFolder ? { ...place, id: KEPT_ID } : place
}

function placeOf(
  chat: Pick<Conversation, 'workingDir' | 'projectId'>,
  projects: readonly ChatProject[],
  savedFolders: readonly SavedFolder[],
): NewChatPlace | null {
  const dir = chat.workingDir
  const project =
    projects.find((p) => p.id === chat.projectId) ??
    (chat.projectId === NO_PROJECT ? null : projectOf(dir, projects))
  if (project) {
    const [place] = newChatPlaces([project], savedFolders)
    return place && dir
      ? { ...place, folders: [...new Set([dir, ...place.folders])] }
      : (place ?? null)
  }
  if (!dir) return null
  const name =
    savedFolders.find((saved) => saved.path === dir)?.name ??
    dir.split('/').filter(Boolean).at(-1) ??
    dir
  return {
    id: `folder:${dir}`,
    kind: 'folder',
    name,
    folders: [dir],
    lastUsedAt: 0,
    searchTerms: [name, tildePath(dir)],
  }
}

/** The project a chat is in, and the folder a new chat beside it starts in. */
export interface PlaceBeside {
  name: string
  folder: string
}

/**
 * Null when the chat is in no project: then there is nothing to repeat. Where
 * a harness has no projects (`hasProjects`), its folder stands in for one.
 */
export function placeBeside(
  chat:
    | Pick<Conversation, 'workingDir' | 'projectId' | 'noProject'>
    | null
    | undefined,
  projects: readonly ChatProject[],
  recentFolders: readonly string[],
  hasProjects: boolean,
): PlaceBeside | null {
  if (!chat || chat.noProject) return null
  // Only a folder somebody picked is saved. One the harness moved the chat to
  // (a git worktree) is that chat's own, wherever it lies.
  const saved = (path: string) => (folder: string) =>
    normalizeFolder(folder) === normalizeFolder(path)
  const dir = chat.workingDir
  if (!hasProjects) {
    if (!dir || !recentFolders.some(saved(dir))) return null
    return { name: dir.split('/').filter(Boolean).at(-1) ?? dir, folder: dir }
  }
  const project = projectOfChat(chat, projects)
  if (!project) return null
  const folder =
    dir &&
    projectOf(dir, projects)?.id === project.id &&
    [...project.folders, ...recentFolders].some(saved(dir))
      ? dir
      : projectStartFolder(project, projects, recentFolders)
  return folder === undefined ? null : { name: project.name, folder }
}

/** The person said where this chat goes; it was not only filled in. */
export function placeWasChosen(
  chat: Pick<
    Conversation,
    'workingDir' | 'workingDirPrefilled' | 'projectId' | 'noProject'
  >,
): boolean {
  return (
    chat.noProject === true ||
    chat.projectId !== undefined ||
    (chat.workingDir != null && !chat.workingDirPrefilled)
  )
}

export interface MarkedPlace {
  place: NewChatPlace
  /** It is where the chat already is: taking it changes nothing. */
  own: boolean
}

/**
 * The place Enter takes: the chat's own when somebody chose it, else the one
 * used last. Without a "last used" the chat's own again, or none.
 */
export function markedPlace(
  places: readonly NewChatPlace[],
  {
    current,
    chosen,
    lastWasNone,
    foldersRead,
  }: {
    current: NewChatPlace | null
    chosen: boolean
    lastWasNone: boolean
    /** The saved folders are known, so "last used" means something. */
    foldersRead: boolean
  },
): MarkedPlace | null {
  const own = current && { place: current, own: true }
  if (own && chosen) return own
  if (foldersRead) {
    if (lastWasNone) return { place: NO_PROJECT_PLACE, own: false }
    const [last] = [...places].sort(recentFirst)
    if (last && last.lastUsedAt > 0) return { place: last, own: false }
  }
  return own
}

/**
 * The rows with the chat's own place among them, so a search finds it. A kept
 * folder stands right before the project it belongs to, and each says what
 * taking it means. Whatever finds the project finds the kept one first: Enter
 * must not leave the kept folder by accident.
 */
export function withOwnPlace(
  places: readonly NewChatPlace[],
  marked: MarkedPlace | null,
): { places: NewChatPlace[]; marked: MarkedPlace | null } {
  if (!marked?.own) return { places: [...places], marked }
  const own = marked.place
  if (own.id !== KEPT_ID)
    return {
      places: places.map((place) => (place.id === own.id ? own : place)),
      marked,
    }
  const isTwin = (place: NewChatPlace) =>
    place.kind === own.kind &&
    (own.projectId === undefined
      ? place.folders[0] === own.folders[0]
      : place.projectId === own.projectId)
  const twin = places.find(isTwin)
  const kept: NewChatPlace = {
    ...own,
    ...(twin ? { verb: 'Keep working in' } : {}),
    searchTerms: [
      ...(twin ?? own).searchTerms,
      ...own.folders.slice(0, 1).map(tildePath),
    ],
  }
  return {
    places: twin
      ? places.flatMap((place) =>
          isTwin(place)
            ? [kept, { ...place, verb: 'Start fresh from' }]
            : place,
        )
      : [kept, ...places],
    marked: { ...marked, place: kept },
  }
}

/** The list as it is drawn. "No project" is always in it, whatever is typed. */
export function placeGroups(
  places: readonly NewChatPlace[],
  marked: MarkedPlace | null,
  query: string,
): { groups: ChoiceGroup<NewChatPlace>[]; matched: boolean } {
  const of = (kind: NewChatPlace['kind'], from: readonly NewChatPlace[]) =>
    from.filter((place) => place.kind === kind)
  const top = marked?.place
  if (query.trim() !== '') {
    const found = searchChoiceGroups(
      [
        { value: 'projects', label: 'Projects', items: of('project', places) },
        { value: 'folders', label: 'Folders', items: of('folder', places) },
      ],
      // Paths are listed from "~" and end without a slash: so is a typed one.
      tildePath(query.trim()).replace(/(?<=.)\/+$/, ''),
    )
    return {
      groups: [...found, { value: 'none', items: [NO_PROJECT_PLACE] }],
      matched: found.length > 0,
    }
  }
  const rest = places.filter((place) => place.id !== top?.id)
  const groups: ChoiceGroup<NewChatPlace>[] = [
    {
      value: 'marked',
      label: marked?.own ? 'This chat' : 'Last used',
      items: top ? [top] : [],
    },
    { value: 'projects', label: 'Projects', items: of('project', rest) },
    { value: 'folders', label: 'Folders', items: of('folder', rest) },
    {
      value: 'none',
      items: top?.kind === 'none' ? [] : [NO_PROJECT_PLACE],
    },
  ]
  return {
    groups: groups.filter((group) => group.items.length > 0),
    matched: true,
  }
}
