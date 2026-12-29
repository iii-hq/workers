/**
 * The file a reply means by a short path. Agents write `gate.ts`, or a path
 * from their package or repository, where the chat's folder is another one.
 * The path as it is written always wins. When nothing is there, it is tried in
 * the folders the agent worked in, and a file that ends in it is looked for.
 * One that fits is opened; of several, the person chooses.
 */
import { type CallFn, callOr } from './attachments/shared'
import { errText } from './errors'
import { SEARCH_FUNCTION_ID } from './file-search'
import { workspaceScope } from './fs-scope'

/** What a menu shows at a glance, and one to know that there are more. */
const MATCHES = 9

/** Several files could be meant: the person knows which. */
export class SeveralFilesError extends Error {
  constructor(
    /** Their full paths, first those where the agent worked last. */
    readonly files: string[],
    /** The chat's folder. */
    readonly root: string,
    readonly more: boolean,
  ) {
    super('Several files fit.')
  }
}

interface StatWire {
  /** `path` is the real one, with no symlink left in it. */
  results?: {
    path?: string
    success?: boolean
    error?: { code?: string } | null
  }[]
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
 * answer, so the IDE can say what is wrong with it. Rejects with a
 * `SeveralFilesError` when several files could be meant.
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
      real: results[i]?.path ?? place,
      there: results[i]?.success === true,
      missing: results[i]?.error?.code === 'C211',
    }))
  }
  const search = async (where: string) => {
    const { path_matches = [], truncated } = (await call(SEARCH_FUNCTION_ID, {
      query: '',
      path: '.',
      fs_scope: workspaceScope(where),
      include_globs: [`**/${path.replace(/[*?[\]{}]/g, '\\$&')}`],
      search_content: false,
      search_paths: true,
      respect_gitignore: true,
      max_matches: MATCHES,
    })) as SearchWire
    const files = path_matches
      .filter((match) => match.kind !== 'dir')
      .map((match) => match.path)
    // Cut off before a second one: there can be another.
    if (truncated && files.length <= 1) throw new Error('unclear')
    return files
  }
  /** The files `path` names in a folder the agent worked in, and whether the
      folder is a checkout. */
  const lookWhereItWorked = async (where: string) => {
    const places = placesIn(where, path)
    // By itself: one folder the IDE may not read refuses the whole call.
    const looked = await look([...places, `${where}/.git`]).catch((error) => {
      if (errText(error).includes('C215')) return null
      throw error
    })
    if (looked === null) return { where }
    // A folder answers that it is no file; in a linked worktree it is one.
    const checkout = looked.pop()?.missing === false
    const first = looked.find((at) => !at.missing)
    const hit = first?.there ? first.real : undefined
    return { where, hit, checkout, unclear: first && !hit }
  }
  let found: string[] = []
  // Whatever isn't clear is for the IDE to say, about the path as written. The
  // worker answers alike for a file that isn't there and one it protects.
  try {
    const own = (await look(placesIn(root, path))).find((at) => !at.missing)
    if (own) return own.there ? own.place : written
    const folders = (await worked?.().catch(() => [])) ?? []
    const looked = await Promise.all(folders.map(lookWhereItWorked))
    found = await search(root)
    if (found.length === 0) {
      if (looked.some((at) => at.unclear)) return written
      // Another checkout is worth a walk; `/tmp` or a home folder isn't.
      const outside = looked.filter(
        ({ where, checkout }) =>
          checkout && !`${where}/`.startsWith(`${root}/`),
      )
      found = (await Promise.all(outside.map((at) => search(at.where)))).flat()
    }
    found = [...new Set([...looked.flatMap(({ hit }) => hit ?? []), ...found])]
  } catch {
    // An IDE from before one of the two, or a worker that is away.
    return written
  }
  if (found.length <= 1) return found[0] ?? written
  const shown = found.slice(0, MATCHES - 1)
  throw new SeveralFilesError(shown, root, found.length > shown.length)
}
