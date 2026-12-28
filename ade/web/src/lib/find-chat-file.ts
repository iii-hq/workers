/**
 * The file a reply means by a short path. Agents write `gate.ts`, or a path
 * from their package or repository, where the chat's folder is another one.
 * The path as it is written always wins; only when nothing is there, the one
 * file that ends in it is looked for in the chat's folder.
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

/**
 * `path` is the relative path as written, `folder` the one it is meant in.
 * Resolves to an absolute path; to the path as written when there is no better
 * answer, so the IDE can say what is wrong with it. Rejects when several files
 * could be meant: the wrong one would be opened without a word.
 */
export async function findChatFile(
  path: string,
  folder: string,
  invoke?: CallFn,
): Promise<string> {
  const root = folder.replace(/\/+$/, '')
  const written = `${root}/${path}`
  // `./a.ts` and `../a.ts` say exactly where.
  if (/^\.{1,2}\//.test(path)) return written
  const call = callOr(invoke)
  let found: string[]
  try {
    const shorter = withoutRepeatedFolder(path, root)
    const places = shorter ? [written, `${root}/${shorter}`] : [written]
    const { results = [] } = (await call('coder::read-file', {
      paths: places.map((place) => ({ path: place, stat: true })),
    })) as StatWire
    const there = places.find((_, i) => results[i]?.success)
    // Anything but "not found" is for the IDE to say.
    if (there || results[0]?.error?.code !== 'C211') return there ?? written
    const { path_matches = [], truncated } = (await call(SEARCH_FUNCTION_ID, {
      query: '',
      path: '.',
      fs_scope: workspaceScope(root),
      include_globs: [`**/${path.replace(/[*?[\]{}]/g, '\\$&')}`],
      search_content: false,
      search_paths: true,
      respect_gitignore: true,
      max_matches: MATCHES,
    })) as SearchWire
    found = path_matches
      .filter((match) => match.kind !== 'dir')
      .map((match) => match.path)
    if (found.length === 1 && truncated) return written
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
