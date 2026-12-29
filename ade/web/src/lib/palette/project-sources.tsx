import { FolderPlus } from '@iii-workers/icons'
import { remoteProjectSourceIcon } from '@/components/projects/add-project/CommandPaletteAddProject'
import { ITEM_ICON_CLASS } from '@/components/projects/add-project/palette-logic'
import type { ProjectSource } from '@/components/projects/add-project/sources'
import type { PaletteEntry } from './sources'

export const projectSourceIcon = ({ id }: ProjectSource) =>
  id === 'new' || id === 'local' ? (
    <FolderPlus aria-hidden className={ITEM_ICON_CLASS} />
  ) : (
    remoteProjectSourceIcon(id, ITEM_ICON_CLASS)
  )

/** Where "Add project" begins. One that can't be chosen is left out: the page
 *  then lists every source, and says what this one needs. */
export const sourceToOpen = (source: ProjectSource): string | undefined =>
  source.ready ? source.id : undefined

/** The ways to add a project; choosing one opens "Add project" there. */
export function projectSourceEntries(
  sources: readonly ProjectSource[],
  addProject: (source: string | undefined) => void,
): PaletteEntry[] {
  return sources.map((source) => ({
    id: `action:add-project:${source.id}`,
    kind: 'action',
    title: `Add project: ${source.title}`,
    detail: source.description,
    keywords: [...source.searchTerms],
    media: projectSourceIcon(source),
    keepOpen: true,
    run: () => addProject(sourceToOpen(source)),
  }))
}
