import { ProjectDot } from '@/components/projects/ProjectDot'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import { projectStartFolder } from '@/lib/new-chat-places'
import type { PaletteEntry } from './sources'

/** Every project with a folder; choosing one starts a chat in it. */
export function projectEntries(
  projects: readonly ChatProject[],
  recentFolders: readonly string[],
  startChat: (folder: string) => void,
): PaletteEntry[] {
  return projects.flatMap((project): PaletteEntry[] => {
    const folder = projectStartFolder(project, projects, recentFolders)
    if (folder === undefined) return []
    return [
      {
        id: `project:${project.id}`,
        kind: 'project',
        title: project.name,
        detail: tildePath(folder),
        meta: 'New chat',
        keywords: ['project', ...project.folders.map(tildePath)],
        media: <ProjectDot color={project.color} />,
        run: () => startChat(folder),
      },
    ]
  })
}
