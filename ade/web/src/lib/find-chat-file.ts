/**
 * The file a reply means by a short path. Agents write `gate.ts`, or a path
 * from their package or repository, where the chat's folder is another one.
 * The path as it is written always wins. When nothing is there, it is tried in
 * the folders the agent worked in, and then the one file that ends in it is
 * looked for.
 */
import { type CallFn, callOr } from './attachments/shared'
import { SEARCH_FUNCTION_ID } from './file-search'
import { workspaceScope } from './fs-scope'

/** Enough to see that a name isn't the only one, and to say a few. */
const MATCHES = 4

interface StatWire {
  results?: { success?: boolean; error?: { code?: string } | null }[]
}
interface SearchWire {
  path_matches?: { path: string; kind?: string }[]
  truncated?: boolean
}

/** `ade/web/src/a.ts` in a chat that works in `/repo/ade/web`: a path from the
    repository's root repeats the end of the folder. */
function withoutRepeatedFolder(path: string, folder: string): string | null {
  const names = path.split('/')
  const folders = folder.split('/').filter(Boolean)
  for (let n = Math.min(folders.length, names.length - 1); n > 0; n--) {
    if (folders.slice(-n).every((name, i) => name === names[i]))
      return names.slice(n).join('/')
  }
  return null
}

/** The places `path` can mean in `folder`. */
function placesIn(folder: string, path: string): string[] {
  const shorter = withoutRepeatedFolder(path, folder)
  return [path, shorter].flatMap((p) => (p === null ? [] : `${folder}/${p}`))
}

/**
 * `path` is the relative path as written, `folder` the one it is meant in,
 * `worked` the folders the agent worked in, the latest first.
 * Resolves to an absolute path; to the path as written when there is no better
 * answer, so the IDE can say what is wrong with it. Rejects when several files
 * could be meant: the wrong one would be opened without a word.
 */
export async function findChatFile(
  path: string,
  folder: string,
  invoke?: CallFn,
  worked?: () => Promise<string[]>,
): Promise<string> {
  const root = folder.replace(/\/+$/, '')
  const written = `${root}/${path}`
  // `./a.ts` and `../a.ts` say exactly where.
  if (/^\.{1,2}\//.test(path)) return written
  const call = callOr(invoke)
  const look = async (places: string[]) => {
    const { results = [] } = (await call('coder::read-file', {
      paths: places.map((place) => ({ path: place, stat: true })),
    })) as StatWire
    return places.map((place, i) => ({
      place,
      there: results[i]?.success === true,
      missing: results[i]?.error?.code === 'C211',
    }))
  }
  const search = async (where: string) => {
    const { path_matches = [], truncated = false } = (await call(
      SEARCH_FUNCTION_ID,
      {
        query: '',
        path: '.',
        fs_scope: workspaceScope(where),
        include_globs: [`**/${path.replace(/[*?[\]{}]/g, '\\$&')}`],
        search_content: false,
        search_paths: true,
        respect_gitignore: true,
        max_matches: MATCHES,
      },
    )) as SearchWire
    return {
      files: path_matches
        .filter((match) => match.kind !== 'dir')
        .map((match) => match.path),
      truncated,
    }
  }
  let found: string[] = []
  // Only a clear "nothing here" leads to the next place. Whatever else a place
  // answers is for the IDE to say, about the path as written.
  try {
    const own = (await look(placesIn(root, path))).find((at) => !at.missing)
    if (own) return own.there ? own.place : written
    const folders = (await worked?.().catch(() => [])) ?? []
    const places = folders.flatMap((f) => placesIn(f, path))
    const looked = folders.length > 0 ? await look([...places, ...folders]) : []
    const first = looked.slice(0, places.length).find((at) => !at.missing)
    if (first) return first.there ? first.place : written
    const outside = looked
      .slice(places.length)
      .filter((at) => !at.missing && !`${at.place}/`.startsWith(`${root}/`))
    // One after the other: each of them walks a tree.
    for (const where of [root, ...outside.map((at) => at.place)]) {
      const { files, truncated } = await search(where)
      // Cut off before a second one: there can be another.
      if (truncated && files.length <= 1) return written
      found = files
      if (found.length > 0) break
    }
  } catch {
    // An IDE from before one of the two, or a worker that is away.
    return written
  }
  if (found.length <= 1) return found[0] ?? written
  const names = found
    .slice(0, MATCHES - 1)
    .map((match) =>
      match.startsWith(`${root}/`) ? match.slice(root.length + 1) : match,
    )
  const more = found.length > names.length ? ' and others' : ''
  throw new Error(`Several files fit: ${names.join(', ')}${more}.`)
}
