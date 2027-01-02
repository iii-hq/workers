import { ProjectDot } from '@/components/projects/ProjectDot'
import { ProjectIcon } from '@/components/projects/ProjectIcon'
import type { SidebarRowProject } from './types'

/** What stands for a project before its name: its own icon, or the folder of a
 *  chat that only has one. */
export function SidebarProjectMark({
  project,
}: {
  project: SidebarRowProject | null
}) {
  return project?.chatProject ? (
    <ProjectIcon project={project.chatProject} />
  ) : (
    <ProjectDot color={project?.color} />
  )
}
