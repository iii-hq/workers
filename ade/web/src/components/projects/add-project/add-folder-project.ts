/**
 * A project from a folder that is there, or is made for it.
 *
 * The order of things is T3 Code's (`addProjectForEnvironment` in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a project's name is taken only once here and has up to 40 characters,
 * so a second `web` is called after the folder it is in.
 */
import {
  applyProject,
  getChatProjectsState,
  refreshChatProjects,
} from '@/hooks/use-chat-projects'
import {
  type ChatProject,
  createProject,
  firstFreeColor,
  PROJECT_NAME_MAX,
  parseProjectError,
} from '@/lib/backend/projects'
import { isInvalidWorkspace, validateWorkspaceDir } from '@/lib/working-dir'
import { makeFolder } from './folder-listing'
import {
  findProjectByPath,
  getBrowseParentPath,
  inferProjectTitleFromPath,
} from './paths'

type FolderProject =
  | { readonly kind: 'existing'; readonly project: ChatProject }
  | {
      readonly kind: 'created'
      readonly project: ChatProject
      readonly folder: string
      /** Chats that were in the folder and are in the project now. */
      readonly moved: number
    }

/** `web`, then `acme/web`, then `web 2`, … */
export function projectNamesFor(
  path: string,
  taken: readonly Pick<ChatProject, 'name'>[],
): string[] {
  const title = inferProjectTitleFromPath(path)
  const parent = getBrowseParentPath(path)
  const above = parent ? inferProjectTitleFromPath(parent) : ''
  const used = new Set(taken.map((project) => project.name.toLowerCase()))
  const short = (name: string, end = '') =>
    `${[...name]
      .slice(0, PROJECT_NAME_MAX - end.length)
      .join('')
      .trim()}${end}`
  return [
    short(title),
    ...(/^[^/\\]+$/.test(above) ? [short(`${above}/${title}`)] : []),
    ...Array.from({ length: 20 }, (_, n) => short(title, ` ${n + 2}`)),
  ].filter((name) => name.length > 0 && !used.has(name.toLowerCase()))
}

/** The folder's own path. Made with those above it when it isn't there. */
export async function readyFolder(path: string): Promise<string> {
  let checked = await validateWorkspaceDir(path)
  if (!checked.ok && isInvalidWorkspace(checked)) {
    await makeFolder(path)
    checked = await validateWorkspaceDir(path)
  }
  if (!checked.ok) throw new Error(checked.error)
  return checked.path
}

export async function addFolderProject(
  path: string,
  /** The IDE worker is there; without it the harness takes the path as it is. */
  canCheck: boolean,
): Promise<FolderProject> {
  const projects = () => getChatProjectsState().projects
  const folder = canCheck ? await readyFolder(path) : path
  // Behind a link it can be one of a project's folders.
  const existing = findProjectByPath(projects(), folder)
  if (existing) return { kind: 'existing', project: existing }

  const names = projectNamesFor(folder, projects())
  for (const [at, name] of names.entries()) {
    try {
      const { project, moved } = await createProject({
        name,
        color: firstFreeColor(projects()),
        folders: [folder],
        bring_existing: true,
      })
      applyProject(project)
      void refreshChatProjects()
      return { kind: 'created', project, folder, moved }
    } catch (error) {
      const code = parseProjectError(error)
      // Another window was faster with the name, or with the folder.
      if (code?.code === 'name_taken' && at < names.length - 1) continue
      if (code?.code === 'folder_taken') {
        await refreshChatProjects()
        const holder =
          projects().find((project) => project.id === code.project_id) ??
          findProjectByPath(projects(), folder)
        if (holder) return { kind: 'existing', project: holder }
      }
      throw error
    }
  }
  throw new Error('No name is free for this project.')
}
