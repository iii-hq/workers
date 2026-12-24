import type { SavedFolder } from '@/lib/backend/folders'
import {
  type ChatProject,
  normalizeFolder,
  type ProjectColor,
  projectOf,
  tildePath,
} from '@/lib/backend/projects'
import {
  type ChoiceGroup,
  searchChoiceGroups,
} from '@/lib/project-choice-search'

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
}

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

/** The place Enter takes: the last used one, or "No project" if that was it. */
export function markedPlace(
  places: readonly NewChatPlace[],
  lastWasNone: boolean,
): NewChatPlace {
  if (lastWasNone) return NO_PROJECT_PLACE
  return [...places].sort(recentFirst)[0] ?? NO_PROJECT_PLACE
}

/** The list as it is drawn. "No project" is always in it, whatever is typed. */
export function placeGroups(
  places: readonly NewChatPlace[],
  marked: NewChatPlace,
  query: string,
): { groups: ChoiceGroup<NewChatPlace>[]; matched: boolean } {
  const of = (kind: NewChatPlace['kind'], from: readonly NewChatPlace[]) =>
    from.filter((place) => place.kind === kind)
  if (query.trim() !== '') {
    const found = searchChoiceGroups(
      [
        { value: 'projects', label: 'Projects', items: of('project', places) },
        { value: 'folders', label: 'Folders', items: of('folder', places) },
      ],
      query,
    )
    return {
      groups: [...found, { value: 'none', items: [NO_PROJECT_PLACE] }],
      matched: found.length > 0,
    }
  }
  const rest = places.filter((place) => place.id !== marked.id)
  const groups: ChoiceGroup<NewChatPlace>[] = [
    { value: 'last', label: 'Last used', items: [marked] },
    { value: 'projects', label: 'Projects', items: of('project', rest) },
    { value: 'folders', label: 'Folders', items: of('folder', rest) },
    {
      value: 'none',
      items: marked.kind === 'none' ? [] : [NO_PROJECT_PLACE],
    },
  ]
  return {
    groups: groups.filter((group) => group.items.length > 0),
    matched: true,
  }
}
