// From T3 Code (MIT), see ade/NOTICE.
import type { ChangedFile } from '../../types'

export type TreeRow =
  | { kind: 'folder'; path: string; name: string; depth: number; open: boolean }
  | {
      kind: 'file'
      path: string
      name: string
      depth: number
      file: ChangedFile
    }

interface Folder {
  folders: Map<string, Folder>
  /** Folders by name and files by themselves, in the order of the diff. */
  inside: (string | ChangedFile)[]
}

const folder = (): Folder => ({ folders: new Map(), inside: [] })

/**
 * The rows of the tree, in the order of the diff beside it. A folder that
 * holds only another folder shares its row: `src/lib`.
 */
export function treeRows(
  files: readonly ChangedFile[],
  closed: ReadonlySet<string>,
): TreeRow[] {
  const root = folder()
  for (const file of files) {
    let place = root
    for (const name of file.path.split('/').slice(0, -1)) {
      let next = place.folders.get(name)
      if (!next) {
        next = folder()
        place.folders.set(name, next)
        place.inside.push(name)
      }
      place = next
    }
    place.inside.push(file)
  }
  const rows: TreeRow[] = []
  const walk = (place: Folder, above: string, depth: number) => {
    for (const entry of place.inside) {
      if (typeof entry !== 'string') {
        const { path } = entry
        const name = path.slice(path.lastIndexOf('/') + 1)
        rows.push({ kind: 'file', path, name, depth, file: entry })
        continue
      }
      let name = entry
      let inner = place.folders.get(entry) as Folder
      while (inner.inside.length === 1 && typeof inner.inside[0] === 'string') {
        name = `${name}/${inner.inside[0]}`
        inner = inner.folders.get(inner.inside[0]) as Folder
      }
      const path = `${above}${name}/`
      const open = !closed.has(path)
      rows.push({ kind: 'folder', path, name, depth, open })
      if (open) walk(inner, path, depth + 1)
    }
  }
  walk(root, '', 0)
  return rows
}

/** Every word of the search somewhere in the path. */
export function matchesSearch(path: string, search: string): boolean {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean)
  return words.every((word) => path.toLowerCase().includes(word))
}
